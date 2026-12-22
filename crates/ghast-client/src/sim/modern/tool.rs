//! A stack's own `minecraft:tool` component on 26.x (`Tool`): a server may change, add or remove
//! it, and `Item.getDestroySpeed`, `isCorrectToolForDrops` and `canDestroyBlock` ask the stack.
//!
//! [`HeldItem`] is a small `Copy` value that also answers away from the client
//! (`DigSnapshot::speed`), so it names the component by its place in a table of the process:
//! each different component is read once, however often a stack with it is looked at. A rule's
//! block tag is resolved from the version's own data ([`BlockSet`]: the tags of vanilla's tool
//! rules); any other tag, and a server's change of one, is not known here: such a rule matches no
//! block.

use super::data::{Block, BlockSet};
use super::proto::types::SlotComponentType;
use crate::hands::HeldItem;
use bytes::Bytes;
use ghast_protocol::types::HolderSet;
use ghast_protocol::{Decode, DecodeError, Reader};
use std::collections::HashMap;
use std::num::NonZeroU16;
use std::sync::{LazyLock, PoisonError, RwLock};

/// The most component bytes the table reads (a server could send a new tool with every stack).
/// Past it a stack digs as its item does by default.
const MAX_BYTES: usize = 256 * 1024;

enum Blocks {
    Set(BlockSet),
    /// Block ids, sorted.
    Ids(Box<[u16]>),
}

struct Rule {
    blocks: Blocks,
    speed: Option<f32>,
    correct: Option<bool>,
}

/// `Tool`.
struct StackTool {
    rules: Box<[Rule]>,
    default_speed: f32,
    breaks_in_creative: bool,
}

/// What a stack's facts take from it.
#[derive(Clone, Copy)]
struct Known {
    /// The place in `Table::tools`, from 1.
    place: NonZeroU16,
    breaks_in_creative: bool,
}

#[derive(Default)]
struct Table {
    /// Component bytes to the tool (`None`: they do not read as one).
    known: HashMap<Box<[u8]>, Option<Known>>,
    tools: Vec<StackTool>,
    bytes: usize,
    full: bool,
}

static TABLE: LazyLock<RwLock<Table>> = LazyLock::new(RwLock::default);

impl Rule {
    fn matches(&self, b: Block) -> bool {
        match &self.blocks {
            Blocks::Set(s) => s.contains(b),
            Blocks::Ids(ids) => ids.binary_search(&b.id()).is_ok(),
        }
    }
}

impl StackTool {
    /// `Tool.STREAM_CODEC`: the rules (blocks, speed, correct for drops), the default mining
    /// speed, the damage per block, whether it breaks blocks in creative.
    fn read(value: &Bytes) -> Result<StackTool, DecodeError> {
        let mut r = Reader::new(value);
        let mut rules = Vec::new();
        for _ in 0..r.read_varint()? {
            let blocks = match HolderSet::decode(&mut r)? {
                HolderSet::Tag(tag) => {
                    let set = BlockSet::from_tag(&tag).map(Blocks::Set);
                    if set.is_none() {
                        log::debug!("a tool rule for #{tag}, a block tag without data: ignored");
                    }
                    set
                }
                HolderSet::Ids(ids) => {
                    let mut ids: Vec<u16> =
                        ids.iter().filter_map(|&i| u16::try_from(i).ok()).collect();
                    ids.sort_unstable();
                    Some(Blocks::Ids(ids.into()))
                }
            };
            let speed = r.read_bool()?.then(|| r.read_f32()).transpose()?;
            let correct = r.read_bool()?.then(|| r.read_bool()).transpose()?;
            rules.extend(blocks.map(|blocks| Rule {
                blocks,
                speed,
                correct,
            }));
        }
        let default_speed = r.read_f32()?;
        let _damage_per_block = r.read_varint()?;
        Ok(StackTool {
            rules: rules.into(),
            default_speed,
            breaks_in_creative: r.read_bool()?,
        })
    }

    /// `Tool.getMiningSpeed` and `isCorrectForDrops`: each takes the first matching rule that
    /// says something about it.
    fn on(&self, b: Block) -> (f32, bool) {
        let speed = self
            .rules
            .iter()
            .find(|r| r.speed.is_some() && r.matches(b));
        let correct = self
            .rules
            .iter()
            .find(|r| r.correct.is_some() && r.matches(b));
        (
            speed.and_then(|r| r.speed).unwrap_or(self.default_speed),
            correct.and_then(|r| r.correct).unwrap_or(false),
        )
    }
}

/// Puts the stack's own tool component, if it has one, into its facts. Without one: two tests of
/// the patch's component masks.
#[inline]
pub(crate) fn stack_tool(stack: &ghast_inventory::Stack, held: &mut HeldItem) {
    let Some(p) = stack.components() else { return };
    let ty = SlotComponentType::TOOL.0;
    if let Some(value) = p.get(ty) {
        own_tool(&value, held);
    } else if p.removes(ty) {
        // digs like the empty hand
        held.modern_item = None;
        held.creative_keeps_blocks = false;
    }
}

#[inline(never)]
fn own_tool(value: &Bytes, held: &mut HeldItem) {
    let known = TABLE
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .known
        .get(&value[..])
        .copied();
    if let Some(k) = known.unwrap_or_else(|| add(value)) {
        held.own_tool = Some(k.place);
        held.creative_keeps_blocks = !k.breaks_in_creative;
    }
}

/// Reads a component the table does not know yet.
#[cold]
fn add(value: &Bytes) -> Option<Known> {
    let mut t = TABLE.write().unwrap_or_else(PoisonError::into_inner);
    if let Some(k) = t.known.get(&value[..]) {
        return *k; // another bot's, meanwhile
    }
    let next = u16::try_from(t.tools.len() + 1).ok();
    let next = next.filter(|_| t.bytes + value.len() <= MAX_BYTES);
    let Some(place) = next.and_then(NonZeroU16::new) else {
        if !std::mem::replace(&mut t.full, true) {
            log::warn!("too many different tool components: new ones dig as their item does");
        }
        return None;
    };
    t.bytes += value.len();
    let known = StackTool::read(value).ok().map(|tool| {
        let breaks_in_creative = tool.breaks_in_creative;
        t.tools.push(tool);
        Known {
            place,
            breaks_in_creative,
        }
    });
    t.known.insert(value[..].into(), known);
    known
}

/// The destroy speed on a block and "correct for drops" of the tool at `place`.
#[inline(never)]
pub(super) fn on_block(place: NonZeroU16, b: Block) -> (f32, bool) {
    let table = TABLE.read().unwrap_or_else(PoisonError::into_inner);
    table
        .tools
        .get(usize::from(place.get()) - 1)
        .map_or((1.0, false), |t| t.on(b))
}
