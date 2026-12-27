//! What a firework does when it goes off, out of the stack of a rocket or a star, in one shape for
//! every version (`fireworks` of `Item` in `protocol2.ts`).

use ghast_inventory::{Stack, Version as Inv};
use ghast_protocol::nbt::{Compound, Tag};
use serde_json::{Map, Value, json};

use crate::limits;
use crate::tiles::{list, num};

const SHAPES: [&str; 5] = ["small_ball", "large_ball", "star", "creeper", "burst"];

/// The bursts of a rocket, or the one of a star, and how long the rocket flies.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Fireworks {
    pub(crate) bursts: Vec<Value>,
    /// Gunpowder in it (`None`: the stack does not say).
    pub(crate) flight: Option<i32>,
}

/// Reads the stack (`None`: it is no firework, or says nothing).
pub(crate) fn read(st: &Stack, v: Inv) -> Option<Fireworks> {
    if !st.item_name(v)?.starts_with("firework") {
        return None;
    }
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    if let Some(c) = st.components() {
        use ghast_inventory::modern::component_id;
        if let Some(b) = c.get(component_id(v, "fireworks")?) {
            return modern::rocket(&b);
        }
        let b = c.get(component_id(v, "firework_explosion")?)?;
        return Some(Fireworks {
            bursts: vec![modern::burst(&mut ghast_protocol::Reader::new(&b))?],
            flight: None,
        });
    }
    let root = st.nbt()?.parse().ok()??;
    let root = root.tag.as_compound()?;
    if let Some(c) = root.get("Fireworks").and_then(Tag::as_compound) {
        let bursts = list(c.get("Explosions")).iter().take(limits::BURSTS);
        return Some(Fireworks {
            bursts: bursts.filter_map(Tag::as_compound).map(burst).collect(),
            flight: c.get("Flight").map(|f| num(Some(f))),
        });
    }
    let star = root.get("Explosion")?.as_compound()?;
    Some(Fireworks {
        bursts: vec![burst(star)],
        flight: None,
    })
}

/// One burst, of the tags to 1.16.5.
fn burst(c: &Compound) -> Value {
    let colours = |key| match c.get(key) {
        Some(Tag::IntArray(l)) => &l[..l.len().min(limits::COLOURS)],
        _ => &[],
    };
    let on = |key| num(c.get(key)) != 0;
    let shape = num(c.get("Type"));
    let (trail, twinkle) = (on("Trail"), on("Flicker"));
    json_of(
        shape,
        colours("Colors"),
        colours("FadeColors"),
        trail,
        twinkle,
    )
}

fn json_of(shape: i32, colours: &[i32], fade: &[i32], trail: bool, twinkle: bool) -> Value {
    let rgb = |l: &[i32]| -> Value { l.iter().map(|c| c & 0xff_ffff).collect() };
    let shape = usize::try_from(shape).ok().and_then(|i| SHAPES.get(i));
    let mut j = Map::new();
    // (a shape the game does not know is a small ball to it)
    j.insert("shape".into(), json!(shape.unwrap_or(&SHAPES[0])));
    j.insert("colors".into(), rgb(colours));
    if !fade.is_empty() {
        j.insert("fade".into(), rgb(fade));
    }
    for (key, on) in [("trail", trail), ("twinkle", twinkle)] {
        if on {
            j.insert(key.into(), true.into());
        }
    }
    j.into()
}

/// The components of 26.x.
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
mod modern {
    use ghast_protocol::Reader;
    use serde_json::Value;

    use super::{Fireworks, json_of};
    use crate::limits;

    pub(super) fn rocket(b: &bytes::Bytes) -> Option<Fireworks> {
        let mut r = Reader::new(b);
        let flight = r.read_varint().ok()?;
        let n = usize::try_from(r.read_varint().ok()?).ok()?;
        let bursts = (0..n.min(limits::BURSTS)).map(|_| burst(&mut r));
        Some(Fireworks {
            bursts: bursts.collect::<Option<_>>()?,
            flight: Some(flight),
        })
    }

    pub(super) fn burst(r: &mut Reader<'_>) -> Option<Value> {
        let shape = r.read_varint().ok()?;
        let (colours, fade) = (numbers(r)?, numbers(r)?);
        let (trail, twinkle) = (r.read_bool().ok()?, r.read_bool().ok()?);
        Some(json_of(shape, &colours, &fade, trail, twinkle))
    }

    /// The first [`limits::COLOURS`] of a list; the rest is read past.
    fn numbers(r: &mut Reader<'_>) -> Option<Vec<i32>> {
        let n = usize::try_from(r.read_varint().ok()?).ok()?;
        let kept = n.min(limits::COLOURS);
        let l = (0..kept).map(|_| r.read_i32().ok()).collect();
        r.take((n - kept).checked_mul(4)?).ok()?;
        l
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghast_protocol::nbt::{List, NamedTag, RawNbt};

    fn id(v: Inv, name: &str) -> i32 {
        (1..3000)
            .find(|&i| Stack::new(i, 1, 0).item_name(v) == Some(name))
            .unwrap_or_else(|| panic!("{v:?} {name}"))
    }

    fn map(l: Vec<(&str, Tag)>) -> Tag {
        let l = l.into_iter().map(|(k, v)| (k.to_string(), v));
        Tag::Compound(Compound(l.collect()))
    }

    fn tagged(v: Inv, name: &str, tag: Tag) -> Stack {
        let root = NamedTag {
            name: String::new(),
            tag,
        };
        let nbt = RawNbt::from_named(&root).unwrap();
        Stack::new(id(v, name), 1, 0).with_nbt(Some(nbt))
    }

    /// A star that fades, with both extras.
    fn all_of_it() -> Value {
        json!({"shape": "star", "colors": [0xff_0000, 0xff], "fade": [0xffff],
            "trail": true, "twinkle": true})
    }

    #[test]
    fn tags_to_1_16_5() {
        let explosion = |ty: i8, colours: Vec<i32>| {
            map(vec![
                ("Type", Tag::Byte(ty)),
                ("Colors", Tag::IntArray(colours)),
                ("FadeColors", Tag::IntArray(vec![0xffff])),
                ("Trail", Tag::Byte(1)),
                ("Flicker", Tag::Byte(1)),
            ])
        };
        for (v, rocket, star) in [
            (Inv::V1_8, "fireworks", "firework_charge"),
            (Inv::V1_12, "fireworks", "firework_charge"),
            (Inv::V1_16_5, "firework_rocket", "firework_star"),
        ] {
            let list = |items: Vec<Tag>| {
                Tag::List(List {
                    elem_type: 10,
                    items,
                })
            };
            let with = |items| {
                let c = vec![("Flight", Tag::Byte(2)), ("Explosions", list(items))];
                read(&tagged(v, rocket, map(vec![("Fireworks", map(c))])), v).unwrap()
            };
            let one = with(vec![
                explosion(2, vec![0xff_0000, 0xff]),
                map(vec![("Type", Tag::Byte(9))]),
            ]);
            let plain = json!({"shape": "small_ball", "colors": []});
            assert_eq!(one.bursts, [all_of_it(), plain], "{v:?}");
            assert_eq!(one.flight, Some(2));
            // more than anybody sees
            let many = with(vec![explosion(0, vec![1; 5000]); 300]);
            assert_eq!(many.bursts.len(), limits::BURSTS);
            let colours = many.bursts[0]["colors"].as_array().unwrap();
            assert_eq!(colours.len(), limits::COLOURS);

            let tag = map(vec![("Explosion", explosion(2, vec![0xff_0000, 0xff]))]);
            let of_star = read(&tagged(v, star, tag.clone()), v).unwrap();
            assert_eq!(
                (&of_star.bursts[..], of_star.flight),
                (&[all_of_it()][..], None)
            );
            assert_eq!(read(&tagged(v, "stone", tag), v), None, "no firework");
            assert_eq!(read(&Stack::new(id(v, rocket), 1, 0), v), None);
        }
    }

    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    #[test]
    fn components_of_26() {
        use ghast_inventory::ItemData;
        use ghast_inventory::modern::component_id;
        use ghast_protocol::types::slot::v775::ComponentPatch;
        type Parts = fn(&[(i32, &[u8])], &[i32]) -> ComponentPatch;
        let all: [(Inv, Parts); 4] = [
            (Inv::V26_1, ComponentPatch::from_parts),
            (Inv::V26_2, ComponentPatch::from_parts_776),
            (Inv::V26_3, ComponentPatch::from_parts_777),
            (Inv::V26_4, ComponentPatch::from_parts_778),
        ];
        let ints = |l: &[i32]| -> Vec<u8> {
            let count = u8::try_from(l.len()).unwrap();
            let bytes = l.iter().flat_map(|i| i.to_be_bytes());
            std::iter::once(count).chain(bytes).collect()
        };
        for (v, patch) in all.into_iter().filter(|(v, _)| v.is_enabled()) {
            let with = |name: &str, component: &str, b: &[u8]| {
                let c = component_id(v, component).unwrap();
                let data = ItemData::Components(Box::new(patch(&[(c, b)], &[])));
                read(&Stack::new(id(v, name), 1, 0).with_data(data), v)
            };
            let burst =
                |colours: &[i32]| [&[2][..], &ints(colours), &ints(&[0xffff]), &[1, 1]].concat();
            let one = burst(&[0xff_0000, 0xff]);
            let star = with("firework_star", "firework_explosion", &one).unwrap();
            assert_eq!((&star.bursts[..], star.flight), (&[all_of_it()][..], None));
            // (what follows a list that was cut is still read right)
            let long = burst(&[1; 100]);
            let b = [&[3, 2][..], &long, &one].concat();
            let rocket = with("firework_rocket", "fireworks", &b).unwrap();
            assert_eq!(rocket.flight, Some(3));
            let colours = rocket.bursts[0]["colors"].as_array().unwrap();
            assert_eq!(colours.len(), limits::COLOURS, "{v:?}");
            assert_eq!(rocket.bursts[1], all_of_it(), "{v:?}");
            let b = [vec![1, 40], one.repeat(40)].concat();
            let many = with("firework_rocket", "fireworks", &b).unwrap();
            assert_eq!(many.bursts.len(), limits::BURSTS);
            assert_eq!(with("firework_rocket", "fireworks", &b[..20]), None);
        }
    }
}
