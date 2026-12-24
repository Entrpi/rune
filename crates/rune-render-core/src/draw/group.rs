//! One spatial scope of the prepared frame, drawn by itself into a target of its own.
//!
//! The frame's instances, atlases and pipelines are used as they are. The scope gets a spatial table
//! in which nothing moves it and nothing clips it, and the target's origin and size, as an offscreen
//! layer does. So the picture is the one the frame would show at offset zero, whatever the scope's
//! offset is now, and the frame's own table isn't touched.

#![forbid(unsafe_code)]

use super::chunks::OneGroup;
use crate::pass::ActivePass;
use crate::{BatchBind, MAX_SPATIAL_NODES, Renderer, SpatialNode};

impl Renderer {
    /// Leaves the draws of scope `sid` out of every frame drawn from now on, or none.
    pub fn leave_out(&mut self, sid: Option<u16>) { self.left_out = sid; }

    /// The scope the frame's picture leaves out.
    pub fn left_out(&self) -> Option<u16> { self.left_out }

    /// Draws scope `sid` of the frame just prepared into `view`, cleared to nothing: the part of it
    /// inside `crop` (`[x0, y0, x1, y1]`, window pixels at offset zero), whose size `view` has.
    ///
    /// Encode it before the frame's own picture, into the same `encoder`. `false`, with nothing
    /// encoded, when this frame isn't drawn from chunks or needs what only the frame's own target has.
    pub fn draw_group(&self, device: &rune_gpu::Device, encoder: &mut rune_gpu::CommandEncoder, view: &rune_gpu::TextureView, sid: u16, crop: [i32; 4]) -> bool {
        let Some(arena) = self.uploads.chunks.as_deref().filter(|_| self.uploads.is_chunk_mode_active()) else { return false };
        let (w, h) = (crop[2] - crop[0], crop[3] - crop[1]);
        if sid == 0 || usize::from(sid) >= MAX_SPATIAL_NODES || w <= 0 || h <= 0 || view.texture().width() != w as u32 || view.texture().height() != h as u32 { return false; }
        // Text that colours subpixels is mixed with what lies under it, and here nothing does.
        if self.has_active_surfaces() || self.has_backdrop_blur() || self.warp_frame_has_spatial() || self.lcd.uber().is_some_and(|lcd| std::ptr::eq(self.draw_pipeline(self.format, None), lcd)) { return false; }

        let table = [SpatialNode::IDENTITY; MAX_SPATIAL_NODES];
        let table = self.group_uniform(device, "group table", bytemuck::cast_slice(&table));
        let origin = self.group_uniform(device, "group origin", bytemuck::cast_slice(&[crop[0] as f32, crop[1] as f32, w as f32, h as f32]));
        let (Some(table), Some(origin)) = (table, origin) else { return false };
        let mut group = OneGroup { sid, binds: Vec::new() };
        for ac in arena.active_chunks.iter().filter(|ac| ac.spatial_id == sid) {
            let Some(slot) = arena.slots.get(&ac.chunk_id) else { return false };
            for (_, kind) in &slot.batches {
                if group.binds.iter().any(|(k, _)| k == kind) { continue; }
                let bind = |atlas: &rune_gpu::Texture, images: &rune_gpu::Texture, plain: bool| {
                    let make = if plain { Self::image_bind_group } else { Self::bind_group };
                    make(device, &self.bind_layout, &self.globals, &table, self.uber.outlines(), atlas, images, &self.image_sampler, Some(&origin))
                };
                let bind = match *kind {
                    BatchBind::Image(page) => match self.images.get(page).and_then(Option::as_ref) {
                        // One level of a compressed picture is bound its own way.
                        Some(_) if self.uploads.block_images.mip_levels.get(page).is_some_and(|m| *m != 0) => return false,
                        Some((texture, _)) => bind(&self.atlas, texture, true),
                        None => bind(&self.atlas, &self.stand_in, false),
                    },
                    BatchBind::Glyph(page) => match self.atlas_pages.get(page) {
                        Some((texture, _)) => bind(texture, texture, false),
                        None => bind(&self.atlas, &self.stand_in, false),
                    },
                };
                group.binds.push((*kind, bind));
            }
        }
        if group.binds.is_empty() { return false; }
        self.flush_uploads(encoder);
        let pass = encoder.begin_render_pass(&rune_gpu::RenderPassDescriptor {
            label: Some("moving group"),
            color_attachments: &[Some(rune_gpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: rune_gpu::Operations { load: rune_gpu::LoadOp::Clear(rune_gpu::Color::TRANSPARENT), store: rune_gpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        }).forget_lifetime();
        let mut active = ActivePass::owned(pass, encoder, view);
        self.draw_chunks_inner(&mut active, self.format, 0..self.count, true, Some(&group));
        true
    }

    fn group_uniform(&self, device: &rune_gpu::Device, label: &'static str, bytes: &[u8]) -> Option<rune_gpu::Buffer> {
        let buffer = device.create_buffer(&rune_gpu::BufferDescriptor { label: Some(label), size: bytes.len() as u64, usage: rune_gpu::BufferUsages::UNIFORM, mapped_at_creation: true });
        buffer.slice(..).get_mapped_range_mut().ok()?.copy_from_slice(bytes);
        buffer.unmap();
        Some(buffer)
    }
}
