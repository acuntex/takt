//! Takt's native TV screen: the playing screen, following the daemon. Back closes it.

mod about_draw;
mod anim;
mod art;
mod bar;
mod batch;
mod button;
mod calib;
mod client;
mod colours;
mod control;
mod dock;
mod dock_draw;
mod draw;
mod event;
mod ffi;
mod frame_draw;
mod frames;
mod http;
mod inks;
mod label;
mod layers;
mod luna;
mod music;
mod onsets;
mod overlay;
mod palette;
mod pixels;
mod plane;
mod prep;
mod progress;
mod react;
mod restart;
mod restart_draw;
mod screen;
mod session;
mod session_draw;
mod settings;
mod settings_draw;
mod sheet;
mod sheet_draw;
mod status;
mod still;
mod tempo;
mod text;
mod tilt;
mod viz;
mod volume;
mod volume_draw;
mod wrap;

use std::ffi::{c_void, CStr};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use client::Event;
use control::Control;
use dock::{Do, Dock, Playing};
use draw::Renderer;
use frame_draw::{Art, Moment};
use screen::Screen;
use settings::{Act, Settings};
use still::Still;
use text::Fonts;

const DAEMON: &str = "127.0.0.1:3927";
/// A floor for one frame, so the loop cannot spin where the swap does not wait for the display.
const FRAME: Duration = Duration::from_millis(16);
/// How often a hidden window looks for events: nothing is drawn meanwhile.
const HIDDEN_POLL: Duration = Duration::from_millis(100);
/// The controls' slide in and out (S 8.3).
const DOCK_IN_MS: f32 = plane::controls::IN_MS;
const DOCK_OUT_MS: f32 = plane::controls::OUT_MS;
/// The settings sheet moving in and out, like every layer (S 8.3).
const SETTINGS_IN_MS: f32 = plane::controls::IN_MS;
const SETTINGS_OUT_MS: f32 = plane::controls::OUT_MS;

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
/// line, for judging what a shader on it can afford.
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

/// Draws until a quit event, or once into a still when the switches ask for one (see `still`).
fn show(sdl: ffi::Sdl, ttf: ffi::Ttf, gl: ffi::Gl, window: *mut c_void) -> Result<(), String> {
    let still = Still::read(|name| std::env::var(name).ok());
    // A recorded session takes the place of the other still switches (see `session_draw`).
    let session = match &still {
        Some(still) => still.session()?,
        None => None,
    };
    let renderer = Renderer::new(gl)?;
    if let Some(still) = still.as_ref().filter(|still| still.shapes()) {
        sheet_draw::draw(&renderer);
        return pixels::save_png(&renderer.read_frame(), &still.path);
    }
    // The first frame goes out before anything else is built: the OS splash shows the same picture,
    // so the screen does not change at the switch. Fonts, textures and the daemon come after.
    if let Some((still, side)) = still.as_ref().and_then(|s| Some((s, s.icon?))) {
        use plane::icon::{place, ICON_FIELD, SUPERSAMPLE};
        renderer.clear(ICON_FIELD);
        let mut batch = batch::Batch::default();
        let field = place(side * SUPERSAMPLE as f32);
        plane::figure::Figure::logo().draw(&mut batch, field, &plane::colours::without_track());
        renderer.batch(&batch);
        return pixels::save_png(&renderer.read_frame(), &still.path);
    }
    if let Some((still, ms)) = still.as_ref().and_then(|s| Some((s, s.splash_ms?))) {
        // A still of the splash shows it at that time on a fixed clock, without waiting.
        let start = Instant::now();
        let mut plane = plane::stage::Stage::with_splash(start);
        let view = Screen::starting(start).view(start);
        for at in (0..=ms as u64).step_by(20) {
            plane.step(start + Duration::from_millis(at), &view, None);
        }
        plane.draw_splash(&renderer);
        return pixels::save_png(&renderer.read_frame(), &still.path);
    }
    let start = Instant::now();
    let mut first = plane::stage::Stage::with_splash(start);
    first.step(start, &Screen::starting(start).view(start), None);
    first.draw_splash(&renderer);
    drop(first);
    // SAFETY: the window and its context are alive.
    unsafe { (sdl.SDL_GL_SwapWindow)(window) };
    let launched = LAUNCHED.get().map_or(0, |at| at.elapsed().as_millis());
    log_line(&format!("first frame at {launched} ms"));
    let fonts = Fonts::open(sdl, ttf)?;
    if let Some((still, share)) = still.as_ref().and_then(|s| Some((s, s.circle()?))) {
        sheet_draw::circle(&renderer, &fonts, share)?;
        return pixels::save_png(&renderer.read_frame(), &still.path);
    }
    if let (Some(still), Some((dir, span))) = (&still, session) {
        // No connection, no Luna call, no splash: only the recording.
        let mut art = Art::default();
        return session_draw::shoot(&renderer, &fonts, &mut art, still, &dir, span);
    }
    let daemon = std::env::var("TAKT_DAEMON").unwrap_or_else(|_| DAEMON.to_owned());
    let events = client::spawn(daemon.clone());
    let mut control = Control::spawn(daemon.clone());
    let mut volume = volume::Chip::new(Instant::now());
    let mut settings = Settings::default();
    let mut settings_presence = anim::Presence::new(
        (SETTINGS_IN_MS, anim::Curve::Out),
        (SETTINGS_OUT_MS, anim::Curve::CoverOut),
        Instant::now(),
    );
    let mut pin_answer: PinAnswer = None;
    let mut screen = Screen::new();
    let mut dock = Dock::new();
    let mut dock_presence = anim::Presence::new(
        (DOCK_IN_MS, anim::Curve::Out),
        (DOCK_OUT_MS, anim::Curve::CoverOut),
        Instant::now(),
    );
    let mut last_track = 0;
    let mut art = Art::default();
    // Logged once: when the first words stand on the screen.
    let mut worded = false;
    let mut raw = [0_u64; event::EVENT_SIZE / 8];
    let mut frames = frames::Frames::new(Instant::now());
    let mut first = true;
    let began = Instant::now();
    let mut heard = false;
    let cursor = ffi::webos_cursor();
    // Its own fonts: the thread that makes the pictures of a track needs them too.
    let prep = prep::Worker::spawn(
        move || Fonts::open(sdl, ttf),
        |fonts: &Result<Fonts, String>, content: plane::stage::Content| {
            fonts
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|fonts| plane::stage::make(fonts, content))
        },
    );
    // The splash's clock starts here, so the setup above takes nothing of its rise. A screen still
    // shows its own picture, without the splash.
    let mut plane = match still {
        Some(_) => plane::stage::Stage::new(Instant::now()),
        None => plane::stage::Stage::with_splash(Instant::now()),
    };
    let mut line = progress::Line::default();
    // The window is hidden or minimised: events are still read, nothing is drawn.
    let mut hidden = false;
    // The Channel setup and the restart hint: the first run of the setup is the hint's first tick.
    let mut hint = restart::Hint::new(Instant::now());
    let mut luna = luna::Real::new();
    let mut hint_presence = anim::Presence::new(
        (HINT_IN_MS, anim::Curve::Out),
        (HINT_OUT_MS, anim::Curve::CoverOut),
        Instant::now(),
    );
    loop {
        let started = Instant::now();
        while let Ok(event) = events.try_recv() {
            heard |= matches!(event, Event::Artwork { .. });
            screen.apply(event, started);
        }
        hint.tick(started, screen.answered(), &mut luna);
        // A still of the restart hint shows it at once.
        let shot_restart = still.as_ref().and_then(Still::restart);
        screen.set_restart(hint.visible() || shot_restart.is_some());
        screen
            .set_not_now(hint.waiting_line_changed() || still.as_ref().is_some_and(Still::stalled));
        let mut view = screen.view(started);
        // The line between updates: by time, with drift and jumps reconciled (see `progress`).
        line.apply(&mut view, started);
        // The dock controls a track; without one only Back means something.
        let track = view.mode.has_track();
        let mut playing = Playing {
            active: track,
            playing: view.playing,
            position_ms: view.position_ms,
            duration_ms: view.duration_ms,
        };
        // A sent Play or Pause shows before the daemon has confirmed it.
        playing.playing = dock.settle(view.playing, started);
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
                // A key or a click during the splash ends it; no key or pointer event does anything
                // else then.
                if plane.splashing() && input.is_some_and(event::splash_eats) {
                    if input.is_some_and(event::skips) {
                        plane.skip(&view);
                    }
                    continue;
                }
                // Activity restarts the long pause's clock; the input that wakes a resting screen
                // may have nothing else to do (OK, Back, a click).
                if let Some(passes) = input.and_then(event::wakes) {
                    if plane.touch() && !passes {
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
                let pointer = match input {
                    Some(event::Input::Window(change)) => {
                        match change {
                            event::Window::Hidden => hidden = true,
                            event::Window::Shown => {
                                hidden = false;
                                plane.touch();
                            }
                            // Home or an overlay took the focus: no dock, no focus look, the music
                            // and the picture go on.
                            event::Window::FocusLost => dock.close(),
                            event::Window::FocusGained => {}
                        }
                        None
                    }
                    Some(event::Input::Motion { x, y }) => Some((overlay::Pointer::Move, x, y)),
                    Some(event::Input::Press { x, y }) => Some((overlay::Pointer::Press, x, y)),
                    Some(event::Input::Release { x, y }) => Some((overlay::Pointer::Release, x, y)),
                    _ => None,
                };
                if let Some((kind, x, y)) = pointer {
                    let effects = overlay::pointer(
                        kind,
                        x as f32,
                        y as f32,
                        plane.layout(),
                        &mut hint,
                        &mut settings,
                        &mut dock,
                        &playing,
                        started,
                        &mut luna,
                    );
                    let outside = (&mut control, &mut dock, &mut pin_answer);
                    if carry_out(effects, outside, (&daemon, sdl), started) {
                        return Ok(());
                    }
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
                        let effects = overlay::key(
                            key,
                            &mut hint,
                            &mut settings,
                            &mut dock,
                            &playing,
                            started,
                            &mut luna,
                        );
                        let outside = (&mut control, &mut dock, &mut pin_answer);
                        if carry_out(effects, outside, (&daemon, sdl), started) {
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
            // The layer closed itself: no dock comes back.
            dock.close();
            pin_answer = None;
        }
        settings.sync_delay(view.output_delay_ms, started);
        settings.sync_name(&view.player);
        // A choice in Settings shows at once on the stage beside the sheet.
        view.beat_reaction = settings.sync_reaction(view.beat_reaction, started);
        // The chip follows the daemon's reports; it needs a link that answers.
        volume.observe(
            (view.volume, view.muted),
            view.mode.reachable(),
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
        // A screen's pictures take a few hundred milliseconds on the TV: a worker makes them
        // while the loop keeps drawing; the newest is shown as soon as it is there.
        if let Some(content) = plane.wants(&view) {
            prep.submit(content);
        }
        while let Some(made) = prep.poll() {
            let uploading = Instant::now();
            plane.take(&renderer, made?);
            // Uploads are the one part of a track change the loop still does itself.
            let took = uploading.elapsed();
            if took >= SLOW {
                log_line(&format!("scene upload took {} ms", took.as_millis()));
            }
        }
        screen.listen(started, view.playing);
        plane.step(started, &view, screen.facts());

        if let Some(still) = &still {
            // A still waits for its pictures.
            if !plane.ready(&view) {
                std::thread::sleep(FRAME);
                continue;
            }
            let Some(at) = still.due(started, began, heard) else {
                std::thread::sleep(FRAME);
                continue;
            };
            let (dock_amount, behind) =
                still.pose(at, &view, &playing, &mut dock, &mut settings, &mut plane);
            let moment = Moment {
                now: at,
                view: &view,
                playing: &playing,
                dock: (&dock, dock_amount),
                settings: (&settings, behind),
                hint: shot_restart.map(|view| (view, 1.0)),
                volume: still.volume().map(|shown| (shown, 1.0)),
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
                &plane,
            )?;
            art.settle(
                &renderer,
                &fonts,
                &Moment {
                    now: at - Duration::from_millis(600),
                    hint: None,
                    ..moment
                },
                &plane,
            )?;
            art.draw(&renderer, &fonts, &moment, &mut plane)?;
            return pixels::save_png(&renderer.read_frame(), &still.path);
        }
        // The dock comes in softly and leaves shorter and accelerating; a key during the exit
        // reverses it from where it is.
        dock_presence.set(dock.visible(), started);
        let dock_amount = dock_presence.value(started);
        settings_presence.set(settings.is_open(), started);
        let behind = settings_presence.value(started);
        // The restart hint's buttons come in softly and leave shorter.
        // A hint that waits for Settings to close is not drawn over it.
        let hint_on_top = overlay::top(hint.visible(), settings.is_open()) == overlay::Layer::Hint;
        hint_presence.set(hint_on_top, started);
        let hint_amount = hint_presence.value(started);
        let moment = Moment {
            now: started,
            view: &view,
            playing: &playing,
            dock: (&dock, dock_amount),
            settings: (&settings, behind),
            hint: (hint_amount > 0.0).then(|| (hint.shown(), hint_amount)),
            volume: volume
                .shown()
                .filter(|_| volume.amount(started) > 0.0)
                .map(|shown| (shown, volume.amount(started))),
        };
        art.draw(&renderer, &fonts, &moment, &mut plane)?;
        let drawn = started.elapsed();
        // SAFETY: the window and its context are alive.
        unsafe { (sdl.SDL_GL_SwapWindow)(window) };
        if std::mem::take(&mut first) {
            eprintln!("takt-app: first screen");
        }
        if !worded && !plane.splashing() && plane.ready(&view) {
            worded = true;
            let launched = LAUNCHED.get().map_or(0, |at| at.elapsed().as_millis());
            log_line(&format!("first words at {launched} ms"));
        }
        if let Some(line) = frames.swapped(Instant::now(), drawn, started.elapsed()) {
            log_line(&line);
        }
        std::thread::sleep(FRAME.saturating_sub(started.elapsed()));
    }
}

/// The restart hint's buttons fade in over this long, and out over the other.
const HINT_IN_MS: f32 = 400.0;
const HINT_OUT_MS: f32 = 250.0;

/// Carries out what the layers left to do (see `overlay`); true when the app should end.
fn carry_out(
    effects: Vec<overlay::Effect>,
    (control, dock, pin_answer): (&mut Control, &mut Dock, &mut PinAnswer),
    (daemon, sdl): (&str, ffi::Sdl),
    now: Instant,
) -> bool {
    for effect in effects {
        match effect {
            overlay::Effect::Media(transport) => control.transport(transport, now),
            overlay::Effect::Dock(act) => {
                if act_on(act, control, dock, now) {
                    return true;
                }
            }
            overlay::Effect::Settings(act) => settings_act(act, control, pin_answer, (daemon, sdl)),
        }
    }
    false
}

/// The PIN the daemon is asked for, on its way.
type PinAnswer = Option<std::sync::mpsc::Receiver<Option<String>>>;

/// Carries out what Settings asked for.
fn settings_act(
    act: Act,
    control: &mut Control,
    pin_answer: &mut PinAnswer,
    (daemon, sdl): (&str, ffi::Sdl),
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
            // A PIN still on its way belongs to the session that asked: it dies with it. The
            // controls came back in `overlay`.
            *pin_answer = None;
            keyboard(false);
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
