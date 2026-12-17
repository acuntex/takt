//! Which layers of the screen are drawn: all of them, unless the start-up switch names some, so
//! that the cost of each can be read from the frame log on the TV. The variable `TAKT_LAYERS`,
//! or on the TV (where an app gets no environment) the content of `/tmp/takt-layers`, lists the
//! layers to leave out, separated by spaces or commas; names it does not know are ignored.

/// A layer of the playing screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    /// The room's whole pass: the picture, the tint and the noise (a flat clear colour instead).
    Room,
    /// The room's glow, light, bands and lift (the music's light on the room).
    Lights,
    /// The room's vignette.
    Vignette,
    /// The room's shadow under the cover.
    Shadow,
    Cover,
    /// The cover's ring and its sheen.
    Ring,
    Sheen,
    Texts,
    /// The small figure beside the status line and the idle dancer.
    Figure,
    Caption,
    Progress,
    Brand,
    /// The new stage's floor and its played part.
    Floor,
    /// The new stage's title.
    Title,
    /// The new stage's dots in the sky, with the cut-outs around what stands in front.
    Sky,
}

const ALL: [(Layer, &str); 15] = [
    (Layer::Room, "room"),
    (Layer::Lights, "lights"),
    (Layer::Vignette, "vignette"),
    (Layer::Shadow, "shadow"),
    (Layer::Cover, "cover"),
    (Layer::Ring, "ring"),
    (Layer::Sheen, "sheen"),
    (Layer::Texts, "texts"),
    (Layer::Figure, "figure"),
    (Layer::Caption, "caption"),
    (Layer::Progress, "progress"),
    (Layer::Brand, "brand"),
    (Layer::Floor, "floor"),
    (Layer::Title, "title"),
    (Layer::Sky, "sky"),
];

/// The layers that are left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Layers {
    off: u16,
}

impl Layers {
    /// The layers a text names as left out.
    pub fn parse(text: &str) -> Layers {
        let mut layers = Layers::default();
        for word in text.split(|c: char| c.is_whitespace() || c == ',') {
            if let Some((layer, _)) = ALL.iter().find(|(_, name)| *name == word) {
                layers.off |= 1 << *layer as u16;
            }
        }
        layers
    }

    /// The variable, or the content of the file; all layers on when neither exists.
    pub fn read() -> Layers {
        let text = std::env::var("TAKT_LAYERS")
            .ok()
            .or_else(|| std::fs::read_to_string("/tmp/takt-layers").ok());
        text.map_or(Layers::default(), |t| Layers::parse(&t))
    }

    /// Whether `layer` is drawn.
    pub fn on(self, layer: Layer) -> bool {
        self.off & (1 << layer as u16) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_switch_every_layer_is_drawn() {
        for (layer, _) in ALL {
            assert!(Layers::default().on(layer));
            assert!(Layers::parse("").on(layer));
        }
    }

    #[test]
    fn the_named_layers_are_left_out_and_only_those() {
        let layers = Layers::parse("room, ring\nfigure");
        for (layer, name) in ALL {
            let left_out = matches!(name, "room" | "ring" | "figure");
            assert_eq!(layers.on(layer), !left_out, "{name}");
        }
    }

    #[test]
    fn names_it_does_not_know_and_parts_of_names_change_nothing() {
        assert_eq!(Layers::parse("rooms cov spaceship  ,,"), Layers::default());
    }

    #[test]
    fn every_layer_has_its_own_bit_and_a_name() {
        let names: Vec<&str> = ALL.iter().map(|(_, n)| *n).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ALL.len());
        for (i, (layer, _)) in ALL.iter().enumerate() {
            assert_eq!(*layer as usize, i, "the table follows the enum's order");
        }
    }

    #[test]
    fn the_switch_holds_every_layer() {
        let bits = 8 * std::mem::size_of_val(&Layers::default().off);
        assert!(
            ALL.len() <= bits,
            "{} layers, the switch holds {bits}",
            ALL.len()
        );
    }

    #[test]
    fn the_variable_names_the_layers_to_leave_out() {
        std::env::set_var("TAKT_LAYERS", "ring");
        let layers = Layers::read();
        std::env::remove_var("TAKT_LAYERS");
        assert_eq!(layers, Layers::parse("ring"));
        assert_ne!(layers, Layers::default());
    }
}
