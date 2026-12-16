//! Takt's native TV screen: the playing screen, following the daemon. Back closes it.

mod about_draw;
mod anim;
mod art;
mod avail;
mod calib;
mod client;
mod control;
mod dance;
mod dither;
mod dock;
mod dock_draw;
mod draw;
mod empty;
mod event;
mod ffi;
mod field;
mod figure;
mod figure_draw;
mod frame_draw;
mod frames;
mod handover;
mod http;
mod idle;
mod intro;
mod label;
mod layers;
mod luna;
mod memo;
mod motion;
mod onsets;
mod palette;
mod pixels;
mod plan;
mod prep;
mod progress;
mod react;
#[cfg(test)]
mod replay;
mod restart;
mod restart_draw;
mod scene;
mod screen;
mod settings;
mod settings_draw;
mod shadow;
mod shapes;
mod stage;
mod status;
mod tempo;
mod text;
mod tilt;
mod viz;
mod volume;
mod volume_draw;
mod wrap;

use std::ffi::{c_void, CStr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use client::Event;
use control::Control;
use dock::{Do, Dock, Playing};
use draw::Renderer;
use frame_draw::{draw_intro, Art, Moment, Opening};
use scene::{Scene, Stage};
use screen::{Mode, Screen};
use settings::{Act, Settings};
use text::Fonts;

const DAEMON: &str = "127.0.0.1:3927";
/// A floor for one frame, so the loop cannot spin where the swap does not wait for the display.
const FRAME: Duration = Duration::from_millis(16);
/// How often a hidden window looks for events: nothing is drawn meanwhile.
const HIDDEN_POLL: Duration = Duration::from_millis(100);
/// The dock's slide in, and out at 0.7 times that (the motion guide).
const DOCK_IN_MS: f32 = 450.0;
const DOCK_OUT_MS: f32 = 315.0;
/// The Settings panel's rise, and its leaving at 0.7 times that.
const SETTINGS_IN_MS: f32 = 500.0;
const SETTINGS_OUT_MS: f32 = 350.0;
/// How long a screenshot waits for the daemon's artwork before it takes what it has.
const SHOT_WAIT: Duration = Duration::from_secs(3);

const SDL_INIT_VIDEO: u32 = 0x20;
/// `SDL_GLattr` red, green, blue and alpha sizes.
const SDL_GL_RED_SIZE: i32 = 0;
const SDL_GL_GREEN_SIZE: i32 = 1;
const SDL_GL_BLUE_SIZE: i32 = 2;
const SDL_GL_ALPHA_SIZE: i32 = 3;
const GL_RED_BITS: u32 = 0x0D52;
const GL_RENDERER: u32 = 0x1F01;
const GL_EXTENSIONS: u32 = 0x1F03;
const SDL_GL_CONTEXT_MAJOR_VERSION: i32 = 17;
const SDL_GL_CONTEXT_MINOR_VERSION: i32 = 18;
const SDL_GL_CONTEXT_PROFILE_MASK: i32 = 21;
const SDL_GL_CONTEXT_PROFILE_ES: i32 = 4;
const SDL_WINDOWPOS_CENTERED: i32 = 0x2FFF_0000;
const SDL_WINDOW_FULLSCREEN_OPENGL: u32 = 0x1 | 0x2;

/// A scene upload that takes this long is logged: what a track change still holds the loop with.
const SLOW: Duration = Duration::from_millis(15);

/// Writes a line to stderr and, best effort, to the app's log file the TV keeps in `/tmp`.
pub(crate) fn log_line(line: &str) {
    // The tests write no log (the file on a host would fill with their lines).
    if cfg!(test) {
        return;
    }
    eprintln!("takt-app: {line}");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/tmp/takt-app.log")
    {
        use std::io::Write;
        let _ = writeln!(file, "{line}");
    }
}

fn gl_string(gl: &ffi::Gl, name: u32) -> String {
    // SAFETY: glGetString returns null or a NUL-terminated string that lives as long as the context.
    unsafe {
        let text = (gl.glGetString)(name);
        if text.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(text)
                .to_string_lossy()
                .into_owned()
        }
    }
}

/// The GPU's name and whether it can hold a texture in more than 8 bits per channel, as a log
/// line: that decides whether the room could be computed on the GPU alone.
fn gpu_report(renderer: &str, extensions: &str) -> String {
    let has = |name: &str| extensions.split_whitespace().any(|e| e == name);
    format!(
        "GPU {renderer}: half-float textures {}, float textures {}, half-float render target {}",
        has("GL_OES_texture_half_float"),
        has("GL_OES_texture_float"),
        has("GL_EXT_color_buffer_half_float"),
    )
}

/// The colour depth of the window as a log line; fewer than 8 bits per colour is a warning, since
/// every gradient then bands.
fn colour_report([red, green, blue, alpha]: [i32; 4]) -> String {
    let line = format!("GL bits r{red} g{green} b{blue} a{alpha}");
    if red >= 8 && green >= 8 && blue >= 8 {
        line
    } else {
        format!("{line}: fewer than 8 bits per colour, gradients will band")
    }
}

/// When the process began: the first frame is timed from here.
static LAUNCHED: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn main() -> ExitCode {
    LAUNCHED.get_or_init(Instant::now);
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("takt-app: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let sdl = ffi::Sdl::load()?;
    let ttf = ffi::Ttf::load()?;
    let gl = ffi::Gl::load()?;

    // SAFETY: SDL and GL are called from this thread only, with live arguments.
    let window = unsafe {
        let failed = |what: &str| {
            let error = CStr::from_ptr((sdl.SDL_GetError)()).to_string_lossy();
            format!("{what}: {error}")
        };
        // Without this hint webOS keeps the Back key to itself.
        (sdl.SDL_SetHint)(
            c"SDL_WEBOS_ACCESS_POLICY_KEYS_BACK".as_ptr(),
            c"true".as_ptr(),
        );
        // The Magic Remote's cursor goes away by itself after this many ms without a move.
        (sdl.SDL_SetHint)(c"SDL_WEBOS_CURSOR_SLEEP_TIME".as_ptr(), c"3000".as_ptr());
        if (sdl.SDL_Init)(SDL_INIT_VIDEO) != 0 {
            return Err(failed("SDL_Init"));
        }
        (sdl.SDL_GL_SetAttribute)(SDL_GL_CONTEXT_PROFILE_MASK, SDL_GL_CONTEXT_PROFILE_ES);
        (sdl.SDL_GL_SetAttribute)(SDL_GL_CONTEXT_MAJOR_VERSION, 2);
        // Desktop SDL defaults to 2.1, which GLX refuses for ES.
        (sdl.SDL_GL_SetAttribute)(SDL_GL_CONTEXT_MINOR_VERSION, 0);
        // Without a request SDL picks the config that differs least from 3/3/2 bits: on the TV
        // that may be RGB565, which bands every gradient. The window is opaque: no alpha.
        for (attribute, bits) in [
            (SDL_GL_RED_SIZE, 8),
            (SDL_GL_GREEN_SIZE, 8),
            (SDL_GL_BLUE_SIZE, 8),
            (SDL_GL_ALPHA_SIZE, 0),
        ] {
            (sdl.SDL_GL_SetAttribute)(attribute, bits);
        }
        let window = (sdl.SDL_CreateWindow)(
            c"Takt".as_ptr(),
            SDL_WINDOWPOS_CENTERED,
            SDL_WINDOWPOS_CENTERED,
            draw::WIDTH as i32,
            draw::HEIGHT as i32,
            SDL_WINDOW_FULLSCREEN_OPENGL,
        );
        if window.is_null() {
            return Err(failed("window"));
        }
        if (sdl.SDL_GL_CreateContext)(window).is_null() {
            return Err(failed("GL context"));
        }
        (sdl.SDL_GL_SetSwapInterval)(1);
        // What the TV really gave: the log is the only way to know, since the window may be
        // converted by the compositor and is not the app's to see.
        let mut bits = [0_i32; 4];
        for (i, slot) in bits.iter_mut().enumerate() {
            (gl.glGetIntegerv)(GL_RED_BITS + i as u32, slot);
        }
        log_line(&colour_report(bits));
        log_line(&gpu_report(
            &gl_string(&gl, GL_RENDERER),
            &gl_string(&gl, GL_EXTENSIONS),
        ));
        window
    };

    let result = show(sdl, ttf, gl, window);
    // SAFETY: `show` has returned, so no texture outlives the context.
    unsafe { (sdl.SDL_Quit)() };
    result
}

/// Draws until a quit event, or once into `TAKT_SHOT` when that names a file.
fn show(sdl: ffi::Sdl, ttf: ffi::Ttf, gl: ffi::Gl, window: *mut c_void) -> Result<(), String> {
    let shot = std::env::var_os("TAKT_SHOT").map(PathBuf::from);
    let renderer = Renderer::new(gl)?;
    // The first frame goes out before anything else is built: the OS splash shows the same picture,
    // so the screen does not change at the switch. Fonts, textures and the daemon come after.
    let figure = figure_draw::FigureArt::build(&renderer, intro::BOX.2 as u32);
    draw_intro(&renderer, &figure, (0.0, 1.0, &[]));
    if let Some(path) = &shot {
        // TAKT_SHOT_INTRO_MS shows the intro at that time on a fixed clock, without waiting.
        if let Some(ms) = std::env::var("TAKT_SHOT_INTRO_MS")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
        {
            draw_intro(
                &renderer,
                &figure,
                (intro::phase(ms), intro::dot_pop(ms), &intro::trail(ms)),
            );
            return pixels::save_png(&renderer.read_frame(), path);
        }
    }
    // SAFETY: the window and its context are alive.
    unsafe { (sdl.SDL_GL_SwapWindow)(window) };
    let launched = LAUNCHED.get().map_or(0, |at| at.elapsed().as_millis());
    log_line(&format!("first frame at {launched} ms"));
    // A flat test pattern instead of the screen, to judge the display chain: the env var, or on
    // the TV (where an app gets no environment) the existence of this file.
    let gradient = std::env::var_os("TAKT_GRADIENT_TEST").is_some()
        || std::path::Path::new("/tmp/takt-gradient-test").exists();
    let gradient_art = gradient.then(|| renderer.upload(&art::gradient_strip(12)));
    let fonts = Fonts::open(sdl, ttf)?;
    let daemon = std::env::var("TAKT_DAEMON").unwrap_or_else(|_| DAEMON.to_owned());
    let events = client::spawn(daemon.clone());
    let mut control = Control::spawn(daemon.clone());
    let mut volume = volume::Chip::new(Instant::now());
    let mut settings = Settings::default();
    let mut settings_tween = anim::Tween::new(0.0, 1.0, Instant::now());
    let mut pin_answer: Option<std::sync::mpsc::Receiver<Option<String>>> = None;
    let mut screen = Screen::new();
    let mut dock = Dock::new();
    let mut dock_amount = 0.0_f32;
    let mut dock_tween = anim::Tween::new(0.0, 1.0, Instant::now());
    let mut last_track = 0;
    let mut stage = Stage::default();
    // The intro plays on the first frame's picture; real screens wait for it. A screenshot or the
    // test pattern shows its own picture at once.
    let played = shot.is_none() && !gradient;
    if played && play_intro(&sdl, window, &renderer, &figure, Instant::now()) {
        return Ok(());
    }
    let mut art = Art::new(figure, gradient_art);
    // The landed figure keeps conducting until the first screen is ready; then the dot turns the
    // room on (see `handover`) and the figure flies into its place.
    let mut beats_heard = false;
    let mut hand = if played {
        Hand::Waiting(Instant::now())
    } else {
        Hand::Done
    };
    let mut raw = [0_u64; event::EVENT_SIZE / 8];
    let mut frames = frames::Frames::new(Instant::now());
    let mut first = true;
    let began = Instant::now();
    let shot_at: Option<u64> = std::env::var("TAKT_SHOT_AT_MS")
        .ok()
        .and_then(|v| v.parse().ok());
    // A change in the fake daemon's cycle comes after a few seconds.
    let shot_wait = if shot_at.is_some() {
        Duration::from_secs(15)
    } else {
        Duration::ZERO
    };
    let mut heard = false;
    let cursor = ffi::webos_cursor();
    let mut idle = idle::Idle::new(Instant::now());
    let fixed = scene::Fixed::new();
    // Its own fonts: the thread that makes the playing scene's pictures needs them too.
    let prep = prep::Worker::spawn(
        move || Fonts::open(sdl, ttf),
        |fonts: &Result<Fonts, String>, (revision, spec): (u64, plan::Spec)| {
            let made = fonts
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|fonts| plan::make(fonts, &spec));
            (revision, made)
        },
    );
    let mut preparing: Option<u64> = None;
    let mut smoother = progress::Smoother::default();
    let mut last_fraction = 0.0_f32;
    // The window is hidden or minimised: events are still read, nothing is drawn.
    let mut hidden = false;
    // The Channel setup and the restart hint: the first run of the setup is the hint's first tick.
    let mut hint = restart::Hint::new(Instant::now());
    let mut luna = luna::Real::new();
    let mut hint_tween = anim::Tween::new(0.0, 1.0, Instant::now());
    loop {
        let started = Instant::now();
        while let Ok(event) = events.try_recv() {
            heard |= matches!(event, Event::Artwork { .. });
            screen.apply(event, started);
        }
        hint.tick(started, screen.answered(), &mut luna);
        // TAKT_SHOT_RESTART=ready|failed makes a screenshot show the restart hint at once.
        let shot_restart = shot
            .as_ref()
            .and_then(|_| std::env::var("TAKT_SHOT_RESTART").ok());
        screen.set_restart(hint.visible() || shot_restart.is_some());
        screen.set_not_now(hint.waiting_line_changed());
        screen.tick(started);
        let mut view = screen.view(started);
        // The line between updates: by time, with drift and jumps reconciled (see `progress`).
        let line = smoother.frame(
            started,
            progress::Input {
                target_ms: view.position_ms.map(|p| p as f64),
                speed: view.speed,
                playing: view.playing,
                track: view.track,
            },
        );
        match (view.position_ms, view.duration_ms) {
            // While the old track's fill fades out, the new track's length does not apply to it.
            _ if line.out => view.progress = last_fraction,
            (Some(_), Some(duration)) => {
                view.progress = (line.position_ms / duration as f64).clamp(0.0, 1.0) as f32;
                last_fraction = view.progress;
                view.position_ms = Some(line.position_ms.max(0.0) as u64);
            }
            _ => {}
        }
        view.fill = line.alpha;
        // The dock controls a track; without one only Back means something.
        let track = matches!(view.mode, Mode::Playing | Mode::Paused);
        let mut playing = Playing {
            active: track,
            playing: view.playing,
            position_ms: view.position_ms,
            duration_ms: view.duration_ms,
        };
        // A sent Play or Pause shows before the daemon has confirmed it.
        playing.playing = dock.settle(view.playing, started);
        // An open layer keeps normal idle off; it dims and closes itself instead (see `Settings`).
        if settings.is_open() || hint.visible() {
            idle.hold(started);
        } else {
            idle.update(started, idle::Kind::of(&view));
        }
        if idle.is_idle() {
            dock.close();
        }
        if std::mem::replace(&mut last_track, view.track) != view.track {
            dock.new_track();
        }
        // SAFETY: the buffer is as large as an SDL_Event and aligned for it.
        unsafe {
            while (sdl.SDL_PollEvent)(raw.as_mut_ptr().cast()) != 0 {
                let bytes: &[u8; event::EVENT_SIZE] = &*raw.as_ptr().cast();
                let input = event::decode(bytes, event::SCANCODE_AT);
                if input.is_some_and(event::quits) {
                    return Ok(());
                }
                // Activity restarts the idle timer; the input that wakes an idle screen may have
                // nothing else to do (OK, Back, a click).
                if let Some(passes) = input.and_then(event::wakes) {
                    if idle.touch(started, idle::Kind::of(&view)) && !passes {
                        continue;
                    }
                }
                // The layer's own wake: the input that undims it does nothing else.
                if input.and_then(event::wakes).is_some() && settings.touch(started) {
                    continue;
                }
                if let (Some(event::Input::Text(typed)), true) = (input, settings.is_open()) {
                    settings.type_text(event::text_of(&typed));
                    continue;
                }
                match input {
                    Some(event::Input::Window(change)) => match change {
                        event::Window::Hidden => hidden = true,
                        event::Window::Shown => {
                            hidden = false;
                            idle.touch(started, idle::Kind::of(&view));
                        }
                        // Home or an overlay took the focus: no dock, no focus look, the music and
                        // the picture go on.
                        event::Window::FocusLost => dock.close(),
                        event::Window::FocusGained => {}
                    },
                    Some(event::Input::Motion { x, y }) if hint.visible() => {
                        hint.pointer_moved(restart_draw::hit(x as f32, y as f32));
                    }
                    Some(event::Input::Press { x, y }) if hint.visible() => {
                        hint.pointer_pressed(restart_draw::hit(x as f32, y as f32));
                    }
                    Some(event::Input::Release { x, y }) if hint.visible() => {
                        let target = restart_draw::hit(x as f32, y as f32);
                        hint.pointer_released_at(target, started, &mut luna);
                    }
                    Some(event::Input::Motion { x, y }) if settings.is_open() => {
                        settings.pointer_moved(settings_target(&settings, x as f32, y as f32));
                    }
                    Some(event::Input::Press { x, y }) if settings.is_open() => {
                        settings.pointer_pressed(settings_target(&settings, x as f32, y as f32));
                    }
                    Some(event::Input::Release { x, y }) if settings.is_open() => {
                        let target = settings_target(&settings, x as f32, y as f32);
                        let act = settings.pointer_released_at(target, started);
                        settings_act(
                            act,
                            &mut dock,
                            &mut control,
                            &mut pin_answer,
                            (&daemon, sdl),
                            started,
                        );
                    }
                    Some(event::Input::Motion { x, y }) => {
                        dock.pointer_moved(dock_draw::hit(x as f32, y as f32), &playing, started);
                    }
                    Some(event::Input::Press { x, y }) => {
                        let hit = dock_draw::hit(x as f32, y as f32);
                        dock.pointer_pressed(hit, &playing, started);
                    }
                    Some(event::Input::Release { x, y }) => {
                        let hit = dock_draw::hit(x as f32, y as f32);
                        let act = dock.pointer_released(hit, &playing, started);
                        if act == Do::OpenSettings {
                            settings.open(started);
                            dock.close();
                        } else if act_on(act, &mut control, &mut dock, started) {
                            return Ok(());
                        }
                    }
                    _ => {}
                }
                // The remote's cursor belongs to the pointer: a key (an arrow, OK, Back) puts the
                // cursor away, a move brings it back.
                if let Some(set) = cursor {
                    match input {
                        Some(event::Input::Key(code)) if event::key(code).is_some() => {
                            let _ = set(0);
                        }
                        Some(event::Input::Motion { .. }) => {
                            let _ = set(1);
                        }
                        _ => {}
                    }
                }
                if let Some(event::Input::Key(code)) = input {
                    if let Some(key) = event::key(code) {
                        control.press(key, started);
                        if let Some(transport) = control::media(key).filter(|_| track) {
                            dock.sent(transport, started);
                            // Not over Settings, and not on a dimmed idle screen.
                            if !settings.is_open() && !idle.is_idle() {
                                dock.raise(started);
                            }
                        }
                        // The hint takes its keys before the dock and Settings do; Back closes
                        // only the hint.
                        if hint.key(key, started, &mut luna) == restart::Taken::Yes {
                            continue;
                        }
                        if settings.is_open() {
                            let act = settings.key_at(key, started);
                            settings_act(
                                act,
                                &mut dock,
                                &mut control,
                                &mut pin_answer,
                                (&daemon, sdl),
                                started,
                            );
                            continue;
                        }
                        let act = dock.key(key, &playing, started);
                        if act == Do::OpenSettings {
                            settings.open(started);
                            dock.close();
                        } else if act_on(act, &mut control, &mut dock, started) {
                            return Ok(());
                        }
                    }
                }
            }
        }
        if hidden {
            std::thread::sleep(HIDDEN_POLL);
            continue;
        }
        dock.sync(&playing);
        let layer = settings.update(started);
        if layer == Act::TimedOut {
            // The layer closed itself: no dock, straight into idle.
            idle.start(started);
            dock.close();
            pin_answer = None;
        }
        settings.sync_delay(view.output_delay_ms, started);
        settings.sync_name(&view.player);
        settings.sync_reaction(view.beat_reaction, started);
        // The chip follows the daemon's reports; it needs a link that answers.
        let reachable = !matches!(
            view.mode,
            Mode::Offline
                | Mode::Brand(
                    screen::Empty::Waiting | screen::Empty::Restart | screen::Empty::Stalled
                )
        );
        volume.observe(
            (view.volume, view.muted),
            reachable,
            view.status_seq,
            started,
        );
        volume.update(started);
        if let Some(ms) = settings.due_delay(started) {
            control.set_delay(ms);
        }
        if let Some(answer) = &pin_answer {
            if let Ok(pin) = answer.try_recv() {
                if let Some(pin) = pin {
                    settings.pin_read(pin);
                }
                pin_answer = None;
            }
        }
        let act = dock.tick(started);
        if act_on(act, &mut control, &mut dock, started) {
            return Ok(());
        }
        match plan::Spec::of(&view) {
            // A playing track's pictures take a few hundred milliseconds on the TV: a worker makes
            // them while the loop keeps drawing the scene that is shown.
            Some(spec) if stage.stale(&view) => {
                if preparing != Some(view.revision) {
                    prep.submit((view.revision, spec.clone()));
                    preparing = Some(view.revision);
                }
                // The first scene waits for the pictures made ahead instead of freezing the intro.
                while let Some((revision, plan)) = fixed.ready().then(|| prep.poll()).flatten() {
                    if revision == view.revision {
                        let uploading = Instant::now();
                        stage.update(
                            &view,
                            || Scene::from_plan(&renderer, &fixed, &spec, plan?),
                            started,
                        )?;
                        preparing = None;
                        // Uploads are the one part of a track change the loop still does itself.
                        let took = uploading.elapsed();
                        if took >= SLOW {
                            log_line(&format!("scene upload took {} ms", took.as_millis()));
                        }
                    }
                }
            }
            _ => stage.update(
                &view,
                || Scene::build(&renderer, &fonts, &fixed, &view),
                started,
            )?,
        }
        stage.advance(started);
        let reaction = screen.react(started, view.playing, stage.in_transition());
        // Without a dominant frequency the pitch is neutral, not low.
        let pitch = if reaction.light_level > 0.0 {
            reaction.light_pos
        } else {
            0.5
        };
        idle.dance(started, reaction.loudness, pitch);

        if let Some(path) = &shot {
            // A screenshot waits for what the daemon has to say, but not forever; with
            // TAKT_SHOT_AT_MS it waits for a track change and shows the frame that long into it.
            let waited = began.elapsed();
            let shot_min = Duration::from_millis(
                std::env::var("TAKT_SHOT_MIN_MS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0),
            );
            let at = match shot_at {
                Some(ms) => stage
                    .started()
                    .filter(|_| stage.in_transition())
                    // TAKT_SHOT_MIN_MS skips the changes before it (the first screen's own).
                    .filter(|since| since.saturating_duration_since(began) >= shot_min)
                    .map(|since| since + Duration::from_millis(ms)),
                // TAKT_SHOT_MIN_MS keeps the shot back, e.g. until a lost link shows as offline.
                None => (heard && !stage.in_transition() && waited >= shot_min).then_some(started),
            };
            let Some(at) = at
                .or_else(|| (waited >= SHOT_WAIT.max(shot_wait).max(shot_min)).then_some(started))
            else {
                std::thread::sleep(FRAME);
                continue;
            };
            if let Ok(focus) = std::env::var("TAKT_DOCK") {
                show_dock_for_shot(&mut dock, &focus, &playing, started);
                dock_amount = 1.0;
            }
            // TAKT_POINTER=x,y puts the pointer there, as a hover would.
            if let Some((x, y)) = std::env::var("TAKT_POINTER")
                .ok()
                .and_then(|v| v.split_once(',').map(|(x, y)| (x.to_owned(), y.to_owned())))
                .and_then(|(x, y)| {
                    Some((x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?))
                })
                .filter(|_| track)
            {
                dock.pointer_moved(dock_draw::hit(x, y), &playing, started);
                dock_amount = 1.0;
            }
            // TAKT_SHOT_AFTER_MS shows the animations that far in (the empty screens fade in).
            let after = std::env::var("TAKT_SHOT_AFTER_MS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let at = at + Duration::from_millis(after);
            // TAKT_SHOT_IDLE_S=n shows the screen n seconds without input (idle after 30 or 15).
            if let Some(secs) = std::env::var("TAKT_SHOT_IDLE_S")
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
            {
                let began = at - Duration::from_secs_f32(secs);
                idle = idle::Idle::new(began);
                idle.update(at, idle::Kind::of(&view));
                // A still frame has no history: the block drifts for those seconds in 20 ms steps.
                let mut ms = 0.0;
                while ms + 20.0 < secs * 1000.0 {
                    ms += 20.0;
                    idle.dance(began + Duration::from_secs_f32(ms / 1000.0), 0.0, 0.5);
                }
                idle.dance(at, 0.0, 0.5);
            }
            // TAKT_SETTINGS=pin|reveal|name|longname|delay|reaction|about|done shows the panel with the PIN revealed or the
            // focus on the delay stepper, the beat reaction or Done.
            if let Ok(what) = std::env::var("TAKT_SETTINGS") {
                settings.open(if what == "dim" {
                    at - Duration::from_secs(70)
                } else {
                    at
                });
                if what == "dim" {
                    settings.update(at - Duration::from_secs(2));
                }
                let mut press = |key| settings.key_at(key, at);
                match what.as_str() {
                    "reveal" => {
                        press(event::Key::Ok);
                    }
                    "delay" => {
                        press(event::Key::Down);
                    }
                    "name" => {
                        press(event::Key::Down);
                        press(event::Key::Ok);
                        settings.type_text("s");
                    }
                    "longname" => {
                        press(event::Key::Down);
                        press(event::Key::Ok);
                        settings.type_text(&"W".repeat(40));
                    }
                    "reaction" => {
                        for _ in 0..3 {
                            press(event::Key::Down);
                        }
                    }
                    "about" => {
                        for _ in 0..4 {
                            press(event::Key::Down);
                        }
                        // The card has been up for a second.
                        settings.key_at(event::Key::Ok, at - Duration::from_secs(1));
                    }
                    "done" => {
                        for _ in 0..5 {
                            press(event::Key::Down);
                        }
                    }
                    _ => {}
                }
                if what == "reveal" {
                    settings.pin_read("4821".to_owned());
                }
                dock.close();
                dock_amount = 0.0;
            }
            let behind = if settings.is_open() { 1.0 } else { 0.0 };
            // TAKT_SHOT_FLIGHT_MS=<ms> shows the intro's flight that long after the landing.
            let flight_shot = std::env::var("TAKT_SHOT_FLIGHT_MS")
                .ok()
                .and_then(|v| v.parse::<f32>().ok());
            stage.hold_figure(flight_shot.is_some_and(|ms| ms < intro::FLIGHT_MS));
            if let Some(ms) = flight_shot {
                stage.start_hand_over(at - Duration::from_secs_f32(ms / 1000.0));
            }
            let moment = Moment {
                now: at,
                view: &view,
                playing: &playing,
                stage: &stage,
                idle: &idle,
                reaction: &react::Reaction::REST,
                opening: flight_shot.map_or(Opening::Done, |ms| Opening::Flight { ms, at: 0.0 }),
                beats_heard: false,
                dock: (&dock, dock_amount),
                settings: (&settings, behind),
                hint: shot_restart.as_ref().map(|what| {
                    let view = restart::View {
                        focus: restart::Button::Reboot,
                        held: None,
                        pending: false,
                        failed: what == "failed",
                    };
                    (view, 1.0)
                }),
                // TAKT_VOLUME=<0-100>|muted shows the chip.
                volume: std::env::var("TAKT_VOLUME").ok().map(|what| {
                    let shown = match what.parse::<u8>() {
                        Ok(level) => (level.min(100), false),
                        Err(_) => (30, what == "muted"),
                    };
                    (shown, 1.0)
                }),
            };
            // A still frame has no history: draw the hint, the dock and Settings once earlier, so
            // their focus and press tweens have run their course by the frame that is saved (the
            // scene redraws over them).
            art.settle(
                &renderer,
                &fonts,
                &Moment {
                    now: at - Duration::from_secs(1),
                    dock: (&dock, 0.0),
                    settings: (&settings, 0.0),
                    ..moment
                },
            )?;
            art.settle(
                &renderer,
                &fonts,
                &Moment {
                    now: at - Duration::from_millis(600),
                    hint: None,
                    ..moment
                },
            )?;
            art.draw(&renderer, &fonts, &moment)?;
            return pixels::save_png(&renderer.read_frame(), path);
        }
        // The dock comes in softly and leaves shorter and accelerating; a key during the exit
        // reverses it from where it is.
        if dock.visible() {
            dock_tween.set(started, 1.0, DOCK_IN_MS, anim::Curve::Out);
        } else {
            dock_tween.set(started, 0.0, DOCK_OUT_MS, anim::Curve::CoverOut);
        }
        dock_amount = dock_tween.value(started);
        if settings.is_open() {
            settings_tween.set(started, 1.0, SETTINGS_IN_MS, anim::Curve::Out);
        } else {
            settings_tween.set(started, 0.0, SETTINGS_OUT_MS, anim::Curve::CoverOut);
        }
        let behind = settings_tween.value(started);
        // Once a beat has moved the figure, the splash's dot goes with the beats to the end.
        beats_heard |= figure::Dot::heard(&reaction);
        // The hand-over from the intro: wait for the first screen, then run it from a beat point.
        if let Hand::Waiting(landed) = hand {
            let since = started.saturating_duration_since(landed).as_secs_f32() * 1000.0;
            // The empty "waiting" screen is not worth turning the room on for: the first status
            // comes within this time or the screen shows what it has.
            let ready = stage.has_scene()
                && !stage.stale(&view)
                && (!matches!(view.mode, screen::Mode::Brand(screen::Empty::Waiting))
                    || since >= WAIT_FOR_STATUS_MS);
            if ready {
                // With beats going the dot is on one every moment: start at once; otherwise on
                // the next beat point of the fixed conducting.
                let at = if beats_heard {
                    since
                } else {
                    handover::next_beat(since)
                };
                hand = Hand::Armed(landed, at);
            }
        }
        if let Hand::Armed(landed, at) = hand {
            let since = started.saturating_duration_since(landed).as_secs_f32() * 1000.0;
            if since >= at {
                let begins = landed + Duration::from_secs_f32(at / 1000.0);
                stage.start_hand_over(begins);
                hand = Hand::Running(begins, at);
            }
        }
        if let Hand::Running(begins, _) = hand {
            let ms = started.saturating_duration_since(begins).as_secs_f32() * 1000.0;
            if ms >= handover::DONE_MS {
                hand = Hand::Done;
            }
        }
        stage.hold_figure(matches!(hand, Hand::Running(begins, _)
            if started.saturating_duration_since(begins).as_secs_f32() * 1000.0 < intro::FLIGHT_MS));
        // The restart hint's buttons come in softly and leave shorter.
        if hint.visible() {
            hint_tween.set(started, 1.0, HINT_IN_MS, anim::Curve::Out);
        } else {
            hint_tween.set(started, 0.0, HINT_OUT_MS, anim::Curve::CoverOut);
        }
        let hint_amount = hint_tween.value(started);
        let since = |at: Instant| started.saturating_duration_since(at).as_secs_f32() * 1000.0;
        let moment = Moment {
            now: started,
            view: &view,
            playing: &playing,
            stage: &stage,
            idle: &idle,
            reaction: &reaction,
            opening: match hand {
                Hand::Waiting(landed) | Hand::Armed(landed, _) => Opening::Waiting {
                    since: since(landed),
                },
                Hand::Running(begins, at) => Opening::Flight {
                    ms: since(begins),
                    at,
                },
                Hand::Done => Opening::Done,
            },
            beats_heard,
            dock: (&dock, dock_amount),
            settings: (&settings, behind),
            hint: (hint_amount > 0.0).then(|| (hint.shown(), hint_amount)),
            volume: volume
                .shown()
                .filter(|_| volume.amount(started) > 0.0)
                .map(|shown| (shown, volume.amount(started))),
        };
        art.draw(&renderer, &fonts, &moment)?;
        let drawn = started.elapsed();
        // SAFETY: the window and its context are alive.
        unsafe { (sdl.SDL_GL_SwapWindow)(window) };
        if std::mem::take(&mut first) {
            eprintln!("takt-app: first screen");
        }
        if let Some(line) = frames.swapped(Instant::now(), drawn, started.elapsed()) {
            log_line(&line);
        }
        std::thread::sleep(FRAME.saturating_sub(started.elapsed()));
    }
}

/// Where the start stands once the intro has landed.
#[derive(Clone, Copy)]
enum Hand {
    /// The first screen is not ready: the figure conducts on (landed at this time).
    Waiting(Instant),
    /// It is: the hand-over starts at this many ms after the landing, on a beat point.
    Armed(Instant, f32),
    /// The hand-over began at this time, this many ms after the landing (a beat point).
    Running(Instant, f32),
    Done,
}

/// With no status yet, the first screen is not waited for longer than this after the landing.
const WAIT_FOR_STATUS_MS: f32 = 700.0;
/// The restart hint's buttons fade in over this long, and out over the other.
const HINT_IN_MS: f32 = 400.0;
const HINT_OUT_MS: f32 = 250.0;

/// Plays the start intro on the first frame's picture until it lands or a key or click ends it
/// (that input is consumed). Returns whether the user asked to quit meanwhile. The daemon's
/// events wait in their channel: the screen applies them once the intro is over.
fn play_intro(
    sdl: &ffi::Sdl,
    window: *mut c_void,
    renderer: &Renderer,
    figure: &figure_draw::FigureArt,
    began: Instant,
) -> bool {
    let mut raw = [0_u64; event::EVENT_SIZE / 8];
    let mut skip: Option<intro::Skip> = None;
    loop {
        let frame = Instant::now();
        let ms = intro::clock(began.elapsed().as_secs_f32() * 1000.0);
        // SAFETY: the buffer is as large as an SDL_Event and aligned for it.
        unsafe {
            while (sdl.SDL_PollEvent)(raw.as_mut_ptr().cast()) != 0 {
                let bytes: &[u8; event::EVENT_SIZE] = &*raw.as_ptr().cast();
                match event::decode(bytes, event::SCANCODE_AT) {
                    Some(input) if event::quits(input) => return true,
                    Some(event::Input::Key(_) | event::Input::Press { .. }) => {
                        skip.get_or_insert(intro::Skip::at(ms));
                    }
                    _ => {}
                }
            }
        }
        if intro::finished(ms, skip) {
            return false;
        }
        draw_intro(
            renderer,
            figure,
            (
                intro::phase_with(ms, skip),
                intro::pop_with(ms, skip),
                &intro::trail_with(ms, skip),
            ),
        );
        // SAFETY: the window and its context are alive.
        unsafe { (sdl.SDL_GL_SwapWindow)(window) };
        std::thread::sleep(FRAME.saturating_sub(frame.elapsed()));
    }
}

/// The control under the pointer: the card's Close while About is up, else the panel's controls.
fn settings_target(settings: &Settings, x: f32, y: f32) -> Option<settings::Row> {
    if settings.about_open() {
        about_draw::hit(x, y)
    } else {
        settings_draw::hit(x, y, settings.draft().is_some())
    }
}

/// Carries out what Settings asked for.
fn settings_act(
    act: Act,
    dock: &mut Dock,
    control: &mut Control,
    pin_answer: &mut Option<std::sync::mpsc::Receiver<Option<String>>>,
    (daemon, sdl): (&str, ffi::Sdl),
    now: Instant,
) {
    // SAFETY: SDL is initialised for the life of the loop; these two calls only toggle text input.
    let keyboard = |on: bool| unsafe {
        if on {
            (sdl.SDL_StartTextInput)();
        } else {
            (sdl.SDL_StopTextInput)();
        }
    };
    match act {
        Act::Nothing => {}
        Act::ReadPin => *pin_answer = Some(control::read_pin(daemon.to_owned())),
        Act::TimedOut => {}
        Act::StartText => keyboard(true),
        Act::StopText => keyboard(false),
        Act::SetReaction(level) => control.set_reaction(level),
        Act::SaveName(name) => {
            keyboard(false);
            control.set_name(name);
        }
        Act::Closed => {
            // A PIN still on its way belongs to the session that asked: it dies with it.
            *pin_answer = None;
            keyboard(false);
            dock.show_settings(now);
        }
    }
}

/// Carries out what the dock asked for; true when the app should end.
fn act_on(act: Do, control: &mut Control, dock: &mut Dock, now: Instant) -> bool {
    match act {
        Do::Nothing => {}
        Do::Transport(transport) => {
            control.transport(transport, now);
            dock.sent(transport, now);
        }
        Do::SeekTo(position_ms) => control.seek(position_ms),
        Do::Quit => return true,
        Do::OpenSettings => {}
    }
    false
}

/// Opens the dock with the focus on `focus` for a screenshot.
fn show_dock_for_shot(dock: &mut Dock, focus: &str, playing: &Playing, now: Instant) {
    // A stray pointer event at start may have raised it already: start from a hidden dock.
    dock.close();
    use event::Key;
    dock.key(Key::Down, playing, now);
    match focus {
        "prev" => dock.key(Key::Left, playing, now),
        "next" => dock.key(Key::Right, playing, now),
        "settings" => {
            dock.key(Key::Right, playing, now);
            dock.key(Key::Right, playing, now)
        }
        "seek" => dock.key(Key::Up, playing, now),
        _ => Do::Nothing,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gpu_report_names_the_float_texture_extensions_it_finds() {
        let line = gpu_report(
            "Mali-G71",
            "GL_OES_texture_float GL_OES_texture_half_float GL_EXT_color_buffer_half_float",
        );
        assert_eq!(
            line,
            "GPU Mali-G71: half-float textures true, float textures true, half-float render target true"
        );
        assert!(gpu_report("x", "GL_OES_texture_half_float_linear")
            .contains("half-float textures false"));
    }

    #[test]
    fn eight_bits_per_colour_are_reported_plainly_and_fewer_as_a_warning() {
        assert_eq!(colour_report([8, 8, 8, 0]), "GL bits r8 g8 b8 a0");
        assert_eq!(colour_report([10, 10, 10, 2]), "GL bits r10 g10 b10 a2");
        let rgb565 = colour_report([5, 6, 5, 0]);
        assert!(rgb565.starts_with("GL bits r5 g6 b5 a0"), "{rgb565}");
        assert!(rgb565.contains("will band"));
        assert!(colour_report([8, 8, 7, 0]).contains("will band"));
    }
}
