//! Draws About: the sheet in cream with the logo, what Takt is, the credits and Close. Where it
//! stands is `sheet`.

use std::time::Instant;

use crate::batch::Batch;
use crate::button::{self, Feel, Rest, Shape, FOCUS_MS};
use crate::colours::{ABOUT_FIELD, INK, NEON};
use crate::draw::{tint, Rect, Renderer, HEIGHT, WIDTH};
use crate::label::Label;
use crate::palette::mix;
use crate::plane::colours::without_track;
use crate::plane::figure::{Field, Figure};
use crate::plane::legend::{self, Cap, Item};
use crate::plane::legend_draw::Legends;
use crate::sheet::{self, about, SHEET_X};
use crate::text::{Face, Fonts};

const TITLE_SIZE: i32 = 120;
const TAGLINE_SIZE: i32 = 34;
const SLOGAN_SIZE: i32 = 76;
const NAME_SIZE: i32 = 30;
const CREDIT_SIZE: i32 = 28;
const CLOSE_SIZE: i32 = 30;
/// The logo's figure: px per unit, and where its plane lies under the logo's top.
const LOGO_UNIT: f32 = 1.6;
const LOGO_PLANE: f32 = 7.0;
const RULE: (f32, f32) = (140.0, 6.0);
/// Shares of ink on the field: the name's lines, the credits and the legends.
const NAME_MIX: f32 = 0.88;
const CREDIT_MIX: f32 = 0.7;
const LEGEND_MIX: f32 = 0.55;
/// Where the legends start, to stand under the Close button.
const LEGEND_X: f32 = 1190.0;
const LEGENDS: [Item; 2] = [
    Item {
        cap: Cap::Ok,
        word: "OR",
    },
    Item {
        cap: Cap::Back,
        word: "CLOSE",
    },
];

const NAME: [&str; 2] = [
    "Takt is German for beat, bar and time.",
    "The T is the plane of the beat and the fall of the one.",
];
const CREDITS: [&str; 2] = [
    "Protocol library: syncspin (MIT OR Apache-2.0)",
    "Music and artwork come from your Music Assistant",
];

pub struct AboutArt {
    batch: Batch,
    logo: Figure,
    title: Label,
    tagline: Label,
    slogan: Label,
    name: [Label; 2],
    credits: [Label; 3],
    close: Label,
    feel: Feel,
    legends: Legends,
}

impl AboutArt {
    pub fn build(now: Instant) -> Self {
        Self {
            batch: Batch::default(),
            logo: Figure::logo_with(INK),
            title: Label::new(),
            tagline: Label::new(),
            slogan: Label::new(),
            name: std::array::from_fn(|_| Label::new()),
            credits: std::array::from_fn(|_| Label::new()),
            close: Label::new(),
            feel: Feel::new(now),
            legends: Legends::new(),
        }
    }

    /// Draws About `amount` of the way in from the right (0 to 1).
    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        (amount, now): (f32, Instant),
        version: &str,
        pressed: bool,
    ) -> Result<(), String> {
        if amount <= 0.0 {
            return Ok(());
        }
        let dx = sheet::left(amount) - SHEET_X;
        let middle = about::MIDDLE + dx;
        // Close is the only control: it always has the focus.
        self.feel.set(now, true, pressed, FOCUS_MS);
        let state = (self.feel.focused(now), self.feel.held(now));

        self.batch.clear();
        let field = Rect {
            x: SHEET_X + dx,
            y: 0.0,
            w: WIDTH as f32 - SHEET_X,
            h: HEIGHT as f32,
        };
        self.batch.rect(field, 0.0, tint(ABOUT_FIELD, 1.0));
        let logo = Field {
            x: middle,
            plane: about::SYMBOL.0 + LOGO_PLANE,
            unit: LOGO_UNIT,
        };
        self.logo.draw(&mut self.batch, logo, &without_track());
        let rule = Rect {
            x: middle - RULE.0 / 2.0,
            y: about::RULE,
            w: RULE.0,
            h: RULE.1,
        };
        self.batch.rect(rule, 0.0, tint(NEON, 1.0));
        let close = sheet::close_button();
        let close = Rect {
            x: close.x + dx,
            ..close
        };
        // On cream the focus is ink, with cream on it.
        let rest = Rest {
            fill: ABOUT_FIELD,
            outline: INK,
            width: 2.0,
        };
        let shape = button::draw(&mut self.batch, Shape::pill(close), rest, INK, state);
        renderer.batch(&self.batch);

        let centred = |renderer: &Renderer, label: &Label, face: Face, baseline: f32| {
            if let Some(t) = &label.texture {
                let (w, h) = (t.width as f32, t.height as f32);
                let at = Rect {
                    x: (middle - w / 2.0).round(),
                    y: baseline - fonts.ascent(face, label.size()) as f32,
                    w,
                    h,
                };
                renderer.draw(t, at, tint(label.color(), 1.0));
            }
        };
        let display = Face::Display;
        self.title
            .set_face(renderer, fonts, display, TITLE_SIZE, "TAKT", INK)?;
        centred(renderer, &self.title, display, about::TITLE);
        self.tagline.set(
            renderer,
            fonts,
            TAGLINE_SIZE,
            "A Music Assistant player for LG webOS TVs",
            INK,
        )?;
        centred(renderer, &self.tagline, Face::Sans, about::TAGLINE);
        self.slogan.set_face(
            renderer,
            fonts,
            display,
            SLOGAN_SIZE,
            "THE BEAT, ON THE BIG SCREEN",
            INK,
        )?;
        centred(renderer, &self.slogan, display, about::SLOGAN);
        let name = mix(ABOUT_FIELD, INK, NAME_MIX);
        for ((label, text), y) in self.name.iter_mut().zip(NAME).zip(about::NAME) {
            label.set(renderer, fonts, NAME_SIZE, text, name)?;
            centred(renderer, label, Face::Sans, y);
        }
        let version = format!("Takt {version}");
        let credits = [CREDITS[0], CREDITS[1], version.as_str()];
        let faint = mix(ABOUT_FIELD, INK, CREDIT_MIX);
        for ((label, text), y) in self.credits.iter_mut().zip(credits).zip(about::CREDITS) {
            label.set(renderer, fonts, CREDIT_SIZE, text, faint)?;
            centred(renderer, label, Face::Sans, y);
        }
        let on = mix(INK, ABOUT_FIELD, state.0);
        self.close.set(renderer, fonts, CLOSE_SIZE, "Close", on)?;
        crate::settings_draw::on_button(renderer, &self.close, shape, close.h);
        self.legends.draw(
            renderer,
            fonts,
            &LEGENDS,
            (LEGEND_X + dx, false),
            mix(ABOUT_FIELD, INK, LEGEND_MIX),
            sheet::LEGEND_Y - legend::Y,
        )
    }
}
