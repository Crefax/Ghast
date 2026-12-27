//! The client jars before 26.1 have short names without a meaning in the place of the real ones. They will
//! never change, so what matters is listed: a few names of the machinery here, and in `names-<version>.txt`
//! the classes of models, renderers and layers with their fields. The names given to them are this
//! project's own and those of 26.x; which class is which comes from Yarn and Legacy Yarn (CC0).
//!
//! The lines of a list:
//! ```text
//! pose <class> <name> <field>=<part>…      a model. `head/hat`: put on another part, `saddle?`: hidden,
//!                                          `:cape`: a part of its own for the extra of that name, `-`: none;
//!                                          `head_1=right_ear`: the first part below `head`, which has no field
//! renderer <class> <name> <field>=<role>…
//! extra <class> <kind>[:<slot>] <field>=<role>…
//! fields <class> - <field>=<name>…         a class that needs no name
//! entity <class or field> <name>…
//! layer <class> <field> <name> <part>…     a block's model; field `.`: the renderer has the parts itself,
//!                                          as `<field>=<part>` or, of an array, `<field>.<index>=<part>`
//!                                          (and `bell_body_1=bell_base` as above);
//!                                          `new`: a model nobody holds
//! answer <class> <method> <type> <adult> <baby>
//! ```

use std::collections::HashMap;

/// Name and descriptor of a method.
pub type Method = (&'static str, &'static str);

/// The machinery of drawing.
#[derive(Debug)]
pub struct Core {
    /// Makes all entity renderers in its constructor; the fields it has them in, by entity and by player model.
    pub dispatcher: &'static str,
    pub renderers: &'static str,
    pub players: &'static str,
    /// The same for blocks: class, the static field it has itself in, and the renderers.
    pub blocks: (&'static str, &'static str, &'static str),
    pub identifier: &'static str,

    /// A part of a model: its class and fields.
    pub part: &'static str,
    pub at: [&'static str; 3],
    pub rot: [&'static str; 3],
    /// Shifts a part and its children, in blocks.
    pub offset: Option<[&'static str; 3]>,
    pub visible: &'static str,
    pub hide: Option<&'static str>,
    pub children: &'static str,
    pub cubes: &'static str,
    pub mirror: &'static str,
    pub size: [&'static str; 2],
    pub draw_part: &'static [Method],
    /// A box; what it is made of only its constructor gets.
    pub cube: &'static str,

    pub model: &'static str,
    pub child: &'static str,
    pub draw: Method,
    pub pose: Method,
    pub animate: Method,

    /// What moves, scales and turns the picture.
    pub stack: &'static str,
    pub push: &'static str,
    pub pop: &'static str,
    pub scale: &'static [Method],
    pub translate: &'static [Method],
    pub turn: &'static [Method],

    /// How things are drawn, with their textures (from 1.15 on).
    pub render_type: Option<&'static str>,
    pub renderer: &'static str,
    /// Radius and strength.
    pub shadow: [&'static str; 2],
    pub texture: Method,
    pub living: &'static str,
    pub body: &'static str,
    pub extras: &'static str,
    pub scale_model: Method,
    /// Entities, blocks, items, their lists, the world and the client itself: neither they nor what
    /// extends them is run, they would drag the whole game along.
    pub skip: &'static [&'static str],
}

/// A model of a block.
#[derive(Debug, PartialEq, Eq)]
pub struct Layer {
    pub class: &'static str,
    pub field: &'static str,
    pub name: &'static str,
    /// Which parts of it, none for all.
    pub parts: Vec<&'static str>,
}

/// What an entity says when a model asks: grown up, and as a baby.
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub class: &'static str,
    pub method: Method,
    pub adult: f32,
    pub baby: f32,
}

#[derive(Debug)]
pub struct Names {
    pub core: &'static Core,
    /// Classes and what they are called here.
    pub poses: HashMap<&'static str, &'static str>,
    pub renderers: HashMap<&'static str, &'static str>,
    pub extras: HashMap<&'static str, &'static str>,
    /// Entity types by class or field.
    pub entities: HashMap<&'static str, Vec<&'static str>>,
    /// By class and field: parts of models, models of renderers.
    pub fields: HashMap<(&'static str, &'static str), &'static str>,
    pub layers: Vec<Layer>,
    pub answers: Vec<Answer>,
}

impl Names {
    /// The names of the client jar of a version.
    #[must_use]
    pub fn of(version: &str) -> Option<Names> {
        let (core, text) = match version {
            "1.8.9" => (&V1_8_9, include_str!("names-1.8.9.txt")),
            "1.12.2" => (&V1_12_2, include_str!("names-1.12.2.txt")),
            "1.16.5" => (&V1_16_5, include_str!("names-1.16.5.txt")),
            _ => return None,
        };
        let mut names = Names {
            core,
            poses: HashMap::new(),
            renderers: HashMap::new(),
            extras: HashMap::new(),
            entities: HashMap::new(),
            fields: HashMap::new(),
            layers: Vec::new(),
            answers: Vec::new(),
        };
        for line in text.lines() {
            names.line(line);
        }
        Some(names)
    }

    fn line(&mut self, line: &'static str) {
        let words: Vec<&'static str> = line.split_ascii_whitespace().collect();
        let [what, class, name, ref rest @ ..] = words[..] else {
            return;
        };
        match (what, rest) {
            ("pose", _) => drop(self.poses.insert(class, name)),
            ("renderer", _) => drop(self.renderers.insert(class, name)),
            ("extra", _) => drop(self.extras.insert(class, name)),
            ("entity", _) => drop(self.entities.insert(class, words[2..].to_vec())),
            ("layer", [layer, parts @ ..]) => self.layers.push(Layer {
                class,
                field: name,
                name: layer,
                parts: parts.to_vec(),
            }),
            ("answer", [desc, adult, baby]) => self.answers.push(Answer {
                class,
                method: (name, desc),
                adult: adult.parse().unwrap_or(0.0),
                baby: baby.parse().unwrap_or(0.0),
            }),
            _ => {}
        }
        if ["pose", "renderer", "extra", "fields"].contains(&what) {
            for (field, name) in rest.iter().filter_map(|w| w.split_once('=')) {
                self.fields.insert((class, field), name);
            }
        }
    }
}

static V1_8_9: Core = Core {
    dispatcher: "biu",
    renderers: "k",
    players: "l",
    blocks: ("bhc", "a", "m"),
    identifier: "jy",
    part: "bct",
    at: ["c", "d", "e"],
    rot: ["f", "g", "h"],
    offset: Some(["o", "p", "q"]),
    visible: "j",
    hide: Some("k"),
    children: "m",
    cubes: "l",
    mirror: "i",
    size: ["a", "b"],
    draw_part: &[("a", "(F)V"), ("b", "(F)V")],
    cube: "bcr",
    model: "bbo",
    child: "r",
    draw: ("a", "(Lpk;FFFFFF)V"),
    pose: ("a", "(FFFFFFLpk;)V"),
    animate: ("a", "(Lpr;FFF)V"),
    stack: "bfl",
    push: "E",
    pop: "F",
    scale: &[("a", "(FFF)V"), ("a", "(DDD)V")],
    translate: &[("b", "(FFF)V"), ("b", "(DDD)V")],
    turn: &[("b", "(FFFF)V")],
    render_type: None,
    renderer: "biv",
    shadow: ["c", "d"],
    texture: ("a", "(Lpk;)Ljy;"),
    living: "bjl",
    body: "f",
    extras: "h",
    scale_model: ("a", "(Lpr;F)V"),
    skip: &[
        "pk", "pm", "afh", "afi", "zw", "zy", "db", "adm", "ave", "avd", "bmh",
    ],
};

static V1_12_2: Core = Core {
    dispatcher: "bzf",
    renderers: "k",
    players: "l",
    blocks: ("bwx", "a", "n"),
    identifier: "nf",
    part: "brs",
    at: ["c", "d", "e"],
    rot: ["f", "g", "h"],
    offset: Some(["o", "p", "q"]),
    visible: "j",
    hide: Some("k"),
    children: "m",
    cubes: "l",
    mirror: "i",
    size: ["a", "b"],
    draw_part: &[("a", "(F)V"), ("b", "(F)V")],
    cube: "brq",
    model: "bqf",
    child: "q",
    draw: ("a", "(Lvg;FFFFFF)V"),
    pose: ("a", "(FFFFFFLvg;)V"),
    animate: ("a", "(Lvp;FFF)V"),
    stack: "bus",
    push: "G",
    pop: "H",
    scale: &[("b", "(FFF)V"), ("a", "(DDD)V")],
    translate: &[("c", "(FFF)V"), ("b", "(DDD)V")],
    turn: &[("b", "(FFFF)V")],
    render_type: None,
    renderer: "bzg",
    shadow: ["c", "d"],
    texture: ("a", "(Lvg;)Lnf;"),
    living: "caa",
    body: "f",
    extras: "h",
    scale_model: ("a", "(Lvp;F)V"),
    skip: &[
        "vg", "vi", "aow", "aox", "ain", "air", "fm", "amu", "bib", "bia", "cdp",
    ],
};

static V1_16_5: Core = Core {
    dispatcher: "eet",
    renderers: "f",
    players: "g",
    blocks: ("ecd", "a", "f"),
    identifier: "vk",
    part: "dwn",
    at: ["a", "b", "c"],
    rot: ["d", "e", "f"],
    offset: None,
    visible: "h",
    hide: None,
    children: "n",
    cubes: "m",
    mirror: "g",
    size: ["i", "j"],
    draw_part: &[("a", "(Ldfm;Ldfq;II)V"), ("a", "(Ldfm;Ldfq;IIFFFF)V")],
    cube: "dwn$a",
    model: "duv",
    child: "e",
    draw: ("a", "(Ldfm;Ldfq;IIFFFF)V"),
    pose: ("a", "(Laqa;FFFFF)V"),
    animate: ("a", "(Laqa;FFF)V"),
    stack: "dfm",
    push: "a",
    pop: "b",
    scale: &[("a", "(FFF)V")],
    translate: &[("a", "(DDD)V")],
    turn: &[("a", "(Ld;)V")],
    render_type: Some("eao"),
    renderer: "eeu",
    shadow: ["c", "d"],
    texture: ("a", "(Laqa;)Lvk;"),
    living: "efr",
    body: "e",
    extras: "f",
    scale_model: ("a", "(Laqm;Ldfm;F)V"),
    skip: &[
        "aqa", "aqe", "ceg", "bup", "cck", "blx", "bmd", "gm", "brx", "djz", "eao", "ear", "ekb",
    ],
};
