use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering, fence};

#[doc(hidden)] pub const INITIAL_PERIOD_NS: u64 = 1_000_000_000 / 60;
const MODE_ACTIVE: u8 = 0;
const MODE_STOPPED: u8 = 1;
const MODE_EXPIRED: u8 = 2;

fn coast_code(ticks_left: u8) -> u8 {
    ticks_left.saturating_add(MODE_EXPIRED)
}

/// When a tick began, in resets of its [`Callback`].
#[derive(Clone, Copy)]
#[doc(hidden)] pub struct TickEpoch(u32);

/// One tick, as the thread that services the link saw it, in the units of its backend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[doc(hidden)] pub struct Tick {
    #[doc(hidden)] pub target: u64,
    #[doc(hidden)] pub fired_at: u64,
    /// The `CADisplayLink`'s delivered cadence (`targetTimestamp - timestamp`), for the watchdog
    /// and the presentation drain; 0 when unknown.
    #[doc(hidden)] pub interval_ns: u64,
    /// It arrived with `targetTimestamp <= CACurrentMediaTime()`.
    #[doc(hidden)] pub lagged: bool,
}

/// What passes from the ticks of one native link to the main thread. A link made in its place gets
/// a [`Self::successor`], as a tick of the old one may still be under way.
#[doc(hidden)] pub struct Callback {
    /// Even-odd sequence lock protecting the fields of a [`Tick`] and its epoch, for wait-free
    /// updates by the one thread that ticks and coherent single-reader consumption on the main
    /// thread.
    seq: AtomicU64,
    consumed_seq: AtomicU64,
    /// The last tick whose interval and lag were read, so one taken again isn't counted twice.
    measured_seq: AtomicU64,
    target: AtomicU64,
    fired_at: AtomicU64,
    interval_ns: AtomicU64,
    lagged: AtomicBool,
    /// The `epoch` in which the recorded tick began.
    tick_epoch: AtomicU32,
    /// Counts resets. Stopping a `CADisplayLink` doesn't wait for a tick already under way on the
    /// thread that services it, so such a tick is known by its epoch and dropped.
    epoch: AtomicU32,
    #[doc(hidden)] pub period_ns: AtomicU64,
    /// `MODE_ACTIVE` (0) = active wakes; `MODE_STOPPED` (1) = link stopped/paused, ignore stray
    /// callbacks; `MODE_EXPIRED` (2) = coasting expired, stop pending; `n + 2` = coasting with
    /// `n` ticks left.
    coast: AtomicU8,
    /// Coalesces active-mode wakes until the main thread consumes `target`.
    wake_pending: AtomicBool,
    #[doc(hidden)] pub wake: crate::runtime::Waker,
    #[doc(hidden)] pub host_frequency: f64,
}

impl Callback {
    #[doc(hidden)] pub fn new(wake: crate::runtime::Waker, host_frequency: f64) -> Self {
        Self {
            seq: AtomicU64::new(0),
            consumed_seq: AtomicU64::new(0),
            measured_seq: AtomicU64::new(0),
            target: AtomicU64::new(0),
            fired_at: AtomicU64::new(0),
            interval_ns: AtomicU64::new(0),
            lagged: AtomicBool::new(false),
            tick_epoch: AtomicU32::new(0),
            epoch: AtomicU32::new(0),
            period_ns: AtomicU64::new(INITIAL_PERIOD_NS),
            coast: AtomicU8::new(MODE_STOPPED),
            wake_pending: AtomicBool::new(false),
            wake,
            host_frequency,
        }
    }

    /// A fresh one for the link that takes this one's place, starting from its refresh period.
    #[doc(hidden)] pub fn successor(&self) -> Self {
        let next = Self::new(std::sync::Arc::clone(&self.wake), self.host_frequency);
        next.period_ns.store(self.period_ns.load(Ordering::Relaxed), Ordering::Relaxed);
        next
    }

    #[doc(hidden)] pub fn arm_active(&self) {
        self.coast.store(MODE_ACTIVE, Ordering::SeqCst);
        self.wake_pending.store(false, Ordering::SeqCst);
    }

    #[doc(hidden)] pub fn arm_coast(&self, ticks_left: u8) {
        self.coast.store(coast_code(ticks_left), Ordering::SeqCst);
        self.wake_pending.store(false, Ordering::SeqCst);
    }

    /// Whether the link is stopped/paused and any stray in-flight callbacks should be ignored.
    #[doc(hidden)] pub fn is_stopped(&self) -> bool {
        self.coast.load(Ordering::Acquire) == MODE_STOPPED
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)] pub fn is_wake_pending(&self) -> bool {
        self.wake_pending.load(Ordering::Acquire)
    }

    #[doc(hidden)] pub fn coast_expired(&self) -> bool {
        self.coast.load(Ordering::Acquire) == MODE_EXPIRED
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)] pub fn take_target(&self) -> (u64, u64) {
        self.take_tick().map_or((0, 0), |(tick, _)| (tick.target, tick.fired_at))
    }

    /// The latest tick, if it wasn't taken yet, with `(consumed_seq, prev_consumed_seq)` for
    /// [`Self::unconsume`]. Taken again after that, it carries no interval or lag.
    ///
    /// Clears `wake_pending` before reading, so a tick arriving after this read is guaranteed to
    /// wake the main thread.
    #[doc(hidden)] pub fn take_tick(&self) -> Option<(Tick, (u64, u64))> {
        self.wake_pending.store(false, Ordering::SeqCst);
        loop {
            let s1 = self.seq.load(Ordering::SeqCst);
            let prev = self.consumed_seq.load(Ordering::Relaxed);
            if s1 == prev {
                return None;
            }
            if s1 & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let mut tick = Tick {
                target: self.target.load(Ordering::Relaxed),
                fired_at: self.fired_at.load(Ordering::Relaxed),
                interval_ns: self.interval_ns.load(Ordering::Relaxed),
                lagged: self.lagged.load(Ordering::Relaxed),
            };
            let tick_epoch = self.tick_epoch.load(Ordering::Relaxed);
            fence(Ordering::Acquire);
            let s2 = self.seq.load(Ordering::Relaxed);
            if s1 == s2 {
                self.consumed_seq.store(s1, Ordering::Relaxed);
                if tick_epoch != self.epoch.load(Ordering::Relaxed) { return None; }
                if self.measured_seq.swap(s1, Ordering::Relaxed) == s1 {
                    (tick.interval_ns, tick.lagged) = (0, false);
                }
                return Some((tick, (s1, prev)));
            }
        }
    }

    /// Restores `consumed_seq` back to `prev` if no newer tick has overwritten `consumed`.
    #[doc(hidden)] pub fn unconsume(&self, consumed: u64, prev: u64) {
        if self.seq.load(Ordering::Acquire) == consumed {
            match self.consumed_seq.compare_exchange(
                consumed,
                prev,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) | Err(_) => {}
            }
        }
    }

    /// Disarms callbacks for an idle-paused `CaDisplayLink` while preserving any unclaimed fresh
    /// tick snapshot (`seq`/`consumed_seq`/`target`/`fired_at`).
    ///
    /// When an unchanged quiet `DisplayTick` calls `unclaim()` followed by `coast()`, input
    /// arriving before scanout can still consume that unclaimed tick; if the window stays idle
    /// longer, `resolve_tick`'s freshness check discards the aged snapshot cleanly.
    #[doc(hidden)] pub fn pause_stopped(&self) {
        self.coast.store(MODE_STOPPED, Ordering::SeqCst);
        self.wake_pending.store(false, Ordering::SeqCst);
    }

    /// Disarms the callback for a hard-stopped or detached link so stray in-flight callbacks emit
    /// no wakes and no tick target survives across stop/detach boundaries.
    #[doc(hidden)] pub fn reset(&self) {
        // Stopped first: a tick that sees the new epoch also sees that.
        self.pause_stopped();
        self.epoch.fetch_add(1, Ordering::SeqCst);
        let cur = self.seq.load(Ordering::Relaxed);
        self.consumed_seq.store(cur, Ordering::Relaxed);
    }

    /// Sets `wake_pending` if clear, returning `true` when the caller should wake the main thread.
    ///
    /// Loads `wake_pending` with `SeqCst` before attempting an atomic swap so coalesced ticks
    /// avoid dirtying the cache line while preserving Dekker ordering with [`Self::take_tick`].
    #[inline]
    fn try_arm_wake(&self) -> bool {
        !self.wake_pending.load(Ordering::SeqCst) && !self.wake_pending.swap(true, Ordering::SeqCst)
    }

    /// Begins a tick on the thread that services the link, or `None` while the link is stopped.
    /// Call it first in the callback: a reset from here on drops the tick. One from the moment
    /// before counts as the restarted link's, which it is: same link, same display, same phase.
    #[doc(hidden)] pub fn begin_tick(&self) -> Option<TickEpoch> {
        let epoch = TickEpoch(self.epoch.load(Ordering::SeqCst));
        (self.coast.load(Ordering::SeqCst) != MODE_STOPPED).then_some(epoch)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)] pub fn on_tick(&self, target: u64, fired_at: u64) -> bool {
        self.begin_tick().is_some_and(|began| self.record_tick(began, Tick { target, fired_at, ..Tick::default() }))
    }

    /// Records a tick begun with [`Self::begin_tick`] and returns whether to wake the main thread.
    ///
    /// Coalesces active wakes whenever `wake_pending` is already set (avoiding redundant
    /// `CFRunLoopSourceSignal` wakes and atomic RMWs), and preserves Dekker ordering with
    /// [`Self::take_tick`] so no active tick can miss waking an idle event loop.
    #[doc(hidden)] pub fn record_tick(&self, began: TickEpoch, tick: Tick) -> bool {
        let s = self.seq.load(Ordering::Relaxed);
        self.seq.store(s.wrapping_add(1), Ordering::Relaxed);
        // A reader that sees any field below also sees the odd count above.
        fence(Ordering::Release);
        self.target.store(tick.target, Ordering::Relaxed);
        self.fired_at.store(tick.fired_at, Ordering::Relaxed);
        self.interval_ns.store(tick.interval_ns, Ordering::Relaxed);
        self.lagged.store(tick.lagged, Ordering::Relaxed);
        self.tick_epoch.store(began.0, Ordering::Relaxed);
        self.seq.store(s.wrapping_add(2), Ordering::SeqCst);
        match self.coast.load(Ordering::SeqCst) {
            MODE_ACTIVE => self.try_arm_wake(),
            MODE_STOPPED | MODE_EXPIRED => false,
            _ => {
                let prev = self
                    .coast
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, |m| {
                        (m > MODE_EXPIRED).then(|| m - 1)
                    });
                match prev {
                    Ok(m) => m - 1 == MODE_EXPIRED,
                    Err(MODE_ACTIVE) => self.try_arm_wake(),
                    Err(_) => false,
                }
            }
        }
    }
}
