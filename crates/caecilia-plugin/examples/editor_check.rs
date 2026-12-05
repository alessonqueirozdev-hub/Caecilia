// SPDX-License-Identifier: Apache-2.0
// Copyright (c) 2026 Alesson Queiroz and the Caecilia contributors.

//! Opens the console of built Caecilia bundles inside a host's X11 window,
//! the way a Linux host does, and keeps it running with the host's loop.
//!
//!   xvfb-run -a -s "-screen 0 2560x2560x24" \
//!       cargo run --profile caecilia-release -p caecilia-plugin --example editor_check -- \
//!       <target>/bundled/Caecilia.clap <target>/bundled/Caecilia.vst3
//!
//! This program is the host: a window of its own on the X server (made with
//! `manguebyte-window`), and each bundle loaded through `manguebyte-host`, as
//! Manguebyte's own `x11_editors` tests host its example plugins. A Linux
//! editor has no loop of its own: it asks the host to watch its descriptors
//! (CLAP's `posix-fd-support`, VST 3's `IRunLoop`) and to fire its timers.
//! The loop here tells the plugin about every descriptor it watches on each
//! turn (an editor reads without waiting, so a turn with nothing to read
//! costs nothing) and calls `pump` for the timers and the editor's requests.
//!
//! For each bundle, through its format's own interfaces:
//!
//! - the console opens in the host's window at its size, asks for a
//!   descriptor and a timer, and runs for a second and a half without
//!   closing itself or asking for anything;
//! - it takes a host's scale and a smaller size, the compact console's;
//! - it closes and opens again five times, and each close leaves no
//!   descriptor and no timer behind;
//! - a plugin dropped with its console open takes the console with it.
//!
//! With `--hold <seconds>` before the bundles, the console stays open that
//! long after it opens, for a person (or `xdotool` and a screenshot) to use
//! and look at.
//!
//! It does not read back the pixels the server shows: that needs the X11
//! protocol spoken here too, which Manguebyte's own tests do for its editors.
//! Elsewhere than Linux it says so and does nothing.

#![allow(unsafe_code)]

#[cfg(target_os = "linux")]
fn main() {
    linux::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    println!("editor_check hosts the console in an X11 window: Linux only.");
}

#[cfg(target_os = "linux")]
mod linux {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use manguebyte_gfx::Size;
    use manguebyte_host::any::{Format, Library};
    use manguebyte_host::clap::{ClapPlugin, HostEvent as ClapEvent};
    use manguebyte_host::editor::{EditorRequest, EditorSize, FdInterest, FdWatch};
    use manguebyte_host::vst3::{HostEvent as Vst3Event, Vst3Plugin};
    use manguebyte_window::{App, AppWindowOptions, Handled, ParentWindow, TimerId};

    /// The console's size at scale 1 (`caecilia_plugin::EDITOR_SIZE`).
    const CONSOLE: EditorSize = EditorSize::new(1600, 980);

    /// A size a host may give it, small enough for the compact console.
    const SMALL: EditorSize = EditorSize::new(800, 560);

    pub fn main() {
        let mut paths: Vec<String> = std::env::args().skip(1).collect();
        let mut hold = Duration::from_millis(1500);
        if paths.first().map(String::as_str) == Some("--hold") {
            let seconds: f64 = paths
                .get(1)
                .and_then(|s| s.parse().ok())
                .expect("--hold <seconds>");
            hold = Duration::from_secs_f64(seconds);
            paths.drain(..2);
        }
        assert!(!paths.is_empty(), "give the bundles to check");
        let app = App::new().unwrap_or_else(|e| {
            eprintln!("no X server to open windows on ({e}): run it under xvfb-run");
            std::process::exit(2);
        });
        let host = app
            .open_window(
                AppWindowOptions::new(
                    "Caecilia editor check",
                    Size::new(CONSOLE.width as f32, CONSOLE.height as f32),
                )
                .without_activation(),
                |_: &manguebyte_window::WindowCx<'_>, _| Handled::No,
            )
            .expect("the host's window");
        let parent = host
            .raw_handle()
            .and_then(|id| ParentWindow::x11(id as u64))
            .expect("an X11 window");

        // Everything runs from the host's loop, once its window is on the
        // server.
        let failed = Rc::new(RefCell::new(None));
        let result = Rc::clone(&failed);
        app.set_timer(TimerId(1), 50, move |app| {
            app.kill_timer(TimerId(1));
            let mut any_failed = false;
            for path in &paths {
                match check(path, parent, hold) {
                    Ok(line) => println!("ok    {path}: {line}"),
                    Err(e) => {
                        println!("FAIL  {path}: {e}");
                        any_failed = true;
                    }
                }
            }
            *result.borrow_mut() = Some(any_failed);
            app.quit();
        })
        .expect("a timer");
        app.run().expect("the host's loop");
        drop(host);
        if failed.borrow().unwrap_or(true) {
            std::process::exit(1);
        }
    }

    /// A hosted plugin, CLAP or VST 3, with the calls a host makes for its
    /// editor.
    enum Plug {
        Clap(Box<ClapPlugin>),
        Vst3(Box<Vst3Plugin>),
    }

    /// What the editor asked the host for.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Asked {
        Resize(EditorSize),
        Closed,
    }

    impl Plug {
        fn open(&mut self, parent: ParentWindow, scale: f64) -> Result<EditorSize, String> {
            match self {
                Plug::Clap(p) => p
                    .open_editor(parent, Some(scale))
                    .map_err(|e| e.to_string()),
                Plug::Vst3(p) => p
                    .open_editor(parent, Some(scale))
                    .map_err(|e| e.to_string()),
            }
        }

        fn close(&mut self) {
            match self {
                Plug::Clap(p) => p.close_editor(),
                Plug::Vst3(p) => p.close_editor(),
            }
        }

        fn is_open(&self) -> bool {
            match self {
                Plug::Clap(p) => p.is_editor_open(),
                Plug::Vst3(p) => p.is_editor_open(),
            }
        }

        fn size(&self) -> Option<EditorSize> {
            match self {
                Plug::Clap(p) => p.editor_size(),
                Plug::Vst3(p) => p.editor_size(),
            }
        }

        fn set_size(&mut self, size: EditorSize) -> Result<EditorSize, String> {
            match self {
                Plug::Clap(p) => p.set_editor_size(size).map_err(|e| e.to_string()),
                Plug::Vst3(p) => p.set_editor_size(size).map_err(|e| e.to_string()),
            }
        }

        fn set_scale(&mut self, scale: f64) -> Result<(), String> {
            match self {
                Plug::Clap(p) => p.set_editor_scale(scale).map_err(|e| e.to_string()),
                Plug::Vst3(p) => p.set_editor_scale(scale).map_err(|e| e.to_string()),
            }
        }

        fn fds(&self) -> Vec<FdWatch> {
            match self {
                Plug::Clap(p) => p.editor_fds(),
                Plug::Vst3(p) => p.editor_fds(),
            }
        }

        fn fd_ready(&mut self, fd: i32) {
            let ready = FdInterest {
                read: true,
                ..FdInterest::default()
            };
            match self {
                Plug::Clap(p) => p.editor_fd_ready(fd, ready),
                Plug::Vst3(p) => p.editor_fd_ready(fd, ready),
            }
        }

        fn next_timer(&self) -> Option<Instant> {
            match self {
                Plug::Clap(p) => p.next_editor_timer(),
                Plug::Vst3(p) => p.next_editor_timer(),
            }
        }

        /// The editor's part of what `pump` reports.
        fn pump(&mut self) -> Vec<Asked> {
            let asked = |request| match request {
                EditorRequest::Resize(size) => Some(Asked::Resize(size)),
                EditorRequest::Closed => Some(Asked::Closed),
                _ => None,
            };
            match self {
                Plug::Clap(p) => p
                    .pump()
                    .into_iter()
                    .filter_map(|e| match e {
                        ClapEvent::Editor(r) => asked(r),
                        _ => None,
                    })
                    .collect(),
                Plug::Vst3(p) => p
                    .pump()
                    .into_iter()
                    .filter_map(|e| match e {
                        Vst3Event::Editor(r) => asked(r),
                        _ => None,
                    })
                    .collect(),
            }
        }

        /// Plays the host's loop for `time`: every watched descriptor told,
        /// the timers fired when due. What the editor asked for is returned.
        fn run(&mut self, time: Duration) -> Vec<Asked> {
            let mut asked = Vec::new();
            let end = Instant::now() + time;
            while Instant::now() < end {
                for watch in self.fds() {
                    self.fd_ready(watch.fd);
                }
                asked.extend(self.pump());
                let now = Instant::now();
                let wait = self
                    .next_timer()
                    .map_or(Duration::from_millis(4), |due| {
                        due.saturating_duration_since(now)
                    })
                    .min(Duration::from_millis(4))
                    .min(end.saturating_duration_since(now));
                std::thread::sleep(wait);
            }
            asked
        }

        /// Whether the editor asked for its loop: a descriptor and a timer.
        fn has_loop(&self) -> bool {
            !self.fds().is_empty() && self.next_timer().is_some()
        }
    }

    /// A plugin of the first class in `library`, through its format's own
    /// host.
    fn create(library: &Library) -> Result<Plug, String> {
        let plug = match library.format() {
            Format::Clap => {
                let clap = library.as_clap().ok_or("not a CLAP")?;
                let id = library.plugins().first().ok_or("no plugin")?.id.clone();
                Plug::Clap(Box::new(
                    clap.create(&id).map_err(|e| format!("create: {e}"))?,
                ))
            }
            Format::Vst3 => {
                let vst3 = library.as_vst3().ok_or("not a VST 3")?;
                let class = vst3.classes().first().ok_or("no class")?.id;
                Plug::Vst3(Box::new(
                    vst3.create(class).map_err(|e| format!("create: {e}"))?,
                ))
            }
            other => return Err(format!("{other:?} is not checked here")),
        };
        Ok(plug)
    }

    fn check(path: &str, parent: ParentWindow, hold: Duration) -> Result<String, String> {
        // SAFETY: loading a plugin runs its code; these are our own bundles.
        // The library outlives the plugin made from it.
        let library = unsafe { Library::load(path) }.map_err(|e| format!("load: {e}"))?;
        let mut plug = create(&library)?;

        // Opens at its size, with its loop, and runs (as long as asked).
        let size = plug.open(parent, 1.0).map_err(|e| format!("open: {e}"))?;
        if size != CONSOLE {
            return Err(format!("opened at {size:?}, not {CONSOLE:?}"));
        }
        if !plug.has_loop() {
            return Err("the console asked for no descriptor or no timer".into());
        }
        let asked = plug.run(hold);
        if asked.contains(&Asked::Closed) || !plug.is_open() {
            return Err(format!("the console closed itself: {asked:?}"));
        }
        let watched = plug.fds().len();

        // A host's scale, then a smaller window.
        plug.set_scale(1.5).map_err(|e| format!("scale: {e}"))?;
        let asked = plug.run(Duration::from_millis(300));
        let scaled = plug.size();
        if asked.contains(&Asked::Closed) {
            return Err("the console closed itself on a new scale".into());
        }
        let small = plug.set_size(SMALL).map_err(|e| format!("set size: {e}"))?;
        if small.width > CONSOLE.width * 3 / 2 || small.height > CONSOLE.height * 3 / 2 {
            return Err(format!("asked for {SMALL:?}, took {small:?}"));
        }
        let asked = plug.run(Duration::from_millis(500));
        if asked.contains(&Asked::Closed) || plug.size() != Some(small) {
            return Err(format!("the small console did not stay: {asked:?}"));
        }

        // Closes and opens again, leaving nothing behind.
        for round in 0..5 {
            plug.close();
            if plug.is_open() || !plug.fds().is_empty() || plug.next_timer().is_some() {
                return Err(format!("close {round} left the editor's loop behind"));
            }
            plug.open(parent, 1.0)
                .map_err(|e| format!("open again ({round}): {e}"))?;
            if !plug.has_loop() {
                return Err(format!("opened again ({round}) with no loop"));
            }
            let asked = plug.run(Duration::from_millis(200));
            if asked.contains(&Asked::Closed) {
                return Err(format!("opened again ({round}) and closed itself"));
            }
        }

        // Dropped with the console open.
        drop(plug);
        Ok(format!(
            "console {}x{} with {watched} descriptor(s) and a timer; at scale 1.5 {}; at {}x{}; \
             closed and opened 5 times; dropped open",
            size.width,
            size.height,
            scaled.map_or("?".into(), |s| format!("{}x{}", s.width, s.height)),
            small.width,
            small.height,
        ))
    }
}
