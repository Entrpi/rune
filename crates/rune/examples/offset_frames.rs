//! Real-GPU frames of text and boxes moved by `live_offset`, for comparing two runs pixel by pixel.
//! Usage: `offset_frames <raw file> --script FILE --frames N --scale S`, then `offset_frames compare A B`.
use rune::{App, AppSpec, Color, Cx, El, Live, Spring, TextStyle, col, el, text};
use std::{fs::File, io::{BufWriter, Read, Write}};

static TURN: rune::Icon = rune::Icon { name: "offset-undo", view: 256.0, body: r#"<path d="M232,144a64.07,64.07,0,0,1-64,64H80a8,8,0,0,1,0-16h88a48,48,0,0,0,0-96H51.31l34.35,34.34a8,8,0,0,1-11.32,11.32l-48-48a8,8,0,0,1,0-11.32l48-48A8,8,0,0,1,85.66,45.66L51.31,80H168A64.07,64.07,0,0,1,232,144Z" fill="currentColor"/>"# };

struct State { x: Live<[f32; 2]>, taps: usize }

fn view(s: &State, _: &mut Cx<State>) -> El {
    let words = ["signal harbor violet copper", "meadow lantern granite", "thistle orbit quarry saddle", "ember juniper willow slate"];
    // Icons and emoji have one image each; the rest of a row is text.
    let mixed = std::env::var_os("OFFSET_FRAMES_MIXED").is_some();
    let list = (0..14).fold(col().w_full(), |c, i| {
        let k = (i % 5) as f32;
        if mixed {
            let word = ["signal \u{1F680} harbor", "meadow lantern"][i % 2];
            return c.child(el().key(format!("r{i}")).w_full().h(23.3)
                .child(el().absolute(1.3, 5.2).child(rune::icon(&TURN, [14.0, 11.5][i % 2]).color(Color { r: 0.4, g: 0.8, b: 1., a: 1. })))
                .child(el().absolute(24.4, 2.0).child(text(word).font(TextStyle::new(13., 400.)))));
        }
        c.child(el().key(format!("r{i}")).w_full().h(23.3)
            .child(el().absolute(1.3, 5.2).size(9.1, 11.7).radius(2.0).fill(Color { r: 0.3 + 0.1 * k, g: 0.8 - 0.1 * k, b: 0.5, a: 1. }))
            .child(el().absolute(18.4, 2.0).child(text(words[i % 4]).font(TextStyle::new([13., 13., 11., 16.][i % 4], [400., 600.][i % 2])))))
    });
    el().w_full().h_full().fill(Color { r: 0.06, g: 0.07, b: 0.09, a: 1. })
        .child(el().absolute(4., 4.).size(20., 12.).key("go").fill(Color::BLACK).on_press(|s: &mut State, _: &mut rune::Tx| {
            let to = [-46.6, -13.1, -88.25, 0.][s.taps % 4];
            s.taps += 1;
            s.x.set(match std::env::var("OFFSET_FRAMES_AXIS").as_deref() { Ok("x") => [to, 0.], Ok("xy") => [to * 0.7, to], _ => [0., to] });
        }))
        .child(el().clip_y().absolute(20.4, 30.7).size(260., 180.).key("port").child(list.key("list").live_offset(s.x.smooth(Spring::new(0.4, 0.)))))
}

fn compare() {
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for (path, into) in [(std::env::args().nth(2).unwrap_or_else(a_name), &mut a), (std::env::args().nth(3).unwrap_or_else(a_name), &mut b)] { File::open(path).unwrap().read_to_end(into).unwrap(); }
    let head = |v: &[u8]| (u32::from_le_bytes(v[..4].try_into().unwrap()) as usize, u32::from_le_bytes(v[4..8].try_into().unwrap()) as usize);
    let ((w, h), hb) = (head(&a), head(&b));
    assert_eq!((w, h), hb);
    let size = w * h * 4 + 8;
    assert_eq!(a.len(), b.len());
    let (mut same, mut worst, mut worst_mean) = (0, 0u8, 0f64);
    let frames = a.len() / size;
    let mut means = Vec::new();
    for f in 0..frames {
        let (x, y) = (&a[f * size + 8..][..size - 8], &b[f * size + 8..][..size - 8]);
        let (mut max, mut sum, mut over, mut at) = (0u8, 0u64, 0usize, (0, 0));
        for (i, (p, q)) in x.iter().zip(y).enumerate() {
            let d = p.abs_diff(*q);
            if d > max { max = d; at = (i / 4 % w, i / 4 / w); }
            sum += u64::from(d);
            over += usize::from(d > 8);
        }
        let mean = sum as f64 / (size - 8) as f64;
        same += usize::from(max == 0);
        worst = worst.max(max);
        worst_mean = worst_mean.max(mean);
        means.push((mean, max, over, at));
    }
    let moving: Vec<_> = (1..frames).filter(|&f| a[f * size..][..size] != a[(f - 1) * size..][..size]).collect();
    let mut m: Vec<f64> = moving.iter().map(|&f| means[f].0).collect();
    m.sort_by(f64::total_cmp);
    println!("{} frames move today; mean difference over the picture: median {:.3}, p90 {:.3}, max {:.3} of 255", m.len(), m[m.len() / 2], m[m.len() * 9 / 10], m[m.len() - 1]);
    println!("first glide, frame by frame: {}", moving.iter().take(34).map(|&f| format!("{:.2}", means[f].0)).collect::<Vec<_>>().join(" "));
    println!("{frames} frames of {w}x{h}: {same} identical, worst channel {worst}, worst mean {worst_mean:.4}");
}

fn a_name() -> String { panic!("two files to compare") }

fn main() {
    let mut args = std::env::args().skip(1);
    let first = args.next().expect("a file to write");
    if first == "compare" { compare(); return; }
    let mut out = BufWriter::new(File::create(&first).unwrap());
    App::new(AppSpec::new("Offset frames", (300., 230.), || State { x: Live::new([0., 0.]), taps: 0 }, view))
        .on_captured_frame(move |f| {
            out.write_all(&f.width.to_le_bytes()).and_then(|()| out.write_all(&f.height.to_le_bytes())).and_then(|()| out.write_all(&f.rgba)).and_then(|()| out.flush()).map_err(|e| e.to_string())
        })
        .run();
}
