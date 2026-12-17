//! Which layers of the screen are drawn: all of them, unless the start-up switch names some, so
//! that the cost of each can be read from the frame log on the TV. The variable `TAKT_LAYERS`,
//! or on the TV (where an app gets no environment) the content of `/tmp/takt-layers`, lists the
//! layers to leave out, separated by spaces or commas; names it does not know are ignored.

/// A layer of the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    /// An empty screen's room: the picture and the noise (a flat clear colour instead).
    Room,
    /// An empty screen's centre column.
    Brand,
    /// The stage's cover.
    Cover,
    /// The stage's title.
    Title,
    /// The stage's floor and its played part.
    Floor,
    /// The stage's time, artist, album and knowledge line.
    Texts,
    /// The stage's figure.
    Figure,
    /// The stage's dots in the sky, with the cut-outs around what stands in front.
    Sky,
    /// The floor's skyline from the spectrum.
    Ridge,
    /// The stage's mist at the ictus.
    Mist,
}

const ALL: [(Layer, &str); 10] = [
    (Layer::Room, "room"),
    (Layer::Brand, "brand"),
    (Layer::Cover, "cover"),
    (Layer::Title, "title"),
    (Layer::Floor, "floor"),
    (Layer::Texts, "texts"),
    (Layer::Figure, "figure"),
    (Layer::Sky, "sky"),
    (Layer::Ridge, "ridge"),
    (Layer::Mist, "mist"),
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
        let layers = Layers::parse("room, title\nfigure");
        for (layer, name) in ALL {
            let left_out = matches!(name, "room" | "title" | "figure");
            assert_eq!(layers.on(layer), !left_out, "{name}");
        }
    }

    #[test]
    fn the_mist_can_be_left_out_alone() {
        let layers = Layers::parse("mist");
        assert!(!layers.on(Layer::Mist));
        assert!(layers.on(Layer::Sky) && layers.on(Layer::Figure));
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
        std::env::set_var("TAKT_LAYERS", "title");
        let layers = Layers::read();
        std::env::remove_var("TAKT_LAYERS");
        assert_eq!(layers, Layers::parse("title"));
        assert_ne!(layers, Layers::default());
    }
}
