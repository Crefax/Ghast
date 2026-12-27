//! Compact chunk sections, the storage of every world: block states kept packed with a small
//! palette, at the smallest power-of-two width that holds the section's distinct states.
//!
//! | variant | distinct states | heap bytes | lookup |
//! |---|---|---|---|
//! | [`Section::Uniform`] | 1 (including all air) | 0 | 1 match |
//! | [`Section::Bits1`] | 2 | 512 + 4 | word load, shift, palette load |
//! | [`Section::Bits2`] | 3 – 4 | 1024 + 8 | same |
//! | [`Section::Bits4`] | 5 – 16 | 2048 + 32 | same |
//! | [`Section::Bits8`] | 17 – 256 | 4096 + 512 | same |
//! | [`Section::Direct`] | > 256 | 8192 | 1 load |
//!
//! Power-of-two widths keep every lookup to shifts and masks (no division). The widths match the
//! wire for the common case (vanilla sends 4-bit sections for up to 16 states), so decoding such a
//! section is a byte-swapping copy. Measured on a default-generated 26.1.2 world (see the crate
//! README): 18.6 KB of block storage per overworld chunk, against 38.8 KB with a byte per block.
//!
//! The 1.8.9, 1.12.2 and 1.16.5 worlds store no all-air section ([`crate::Column::section`] is
//! `None` there).
//!
//! With a [`crate::SharedChunks`] store, a world keeps the packed storage of a section it shares
//! with other worlds in the `Shared*` variants ([`Section::Shared4`], ...): the same layout and
//! the same single pointer hop as the boxed variants, behind an `Arc` instead of a `Box`.
//! [`Section::set`] on such a section first copies it into the matching boxed variant (copy on
//! write); a world with a store changes blocks through the store instead, which hands back
//! shared storage again (see [`crate::SharedChunks`]).
//!
//! A palette index past the palette's used entries reads as palette entry 0 of the padded
//! palette (air unless the section was built with air at 0): decoding rejects such indices, so
//! this only matters for sections built by hand.

use std::cell::RefCell;
use std::sync::{Arc, OnceLock, Weak};

/// Number of blocks in a section.
pub const VOLUME: usize = 4096;

/// Section storage shared by the worlds of one [`crate::SharedChunks`] store: immutable and
/// reference counted. It reads like the boxed storage it replaces (`Deref` to the packed type);
/// [`Section::set`] copies it before a change.
pub struct Shared<T>(Arc<Node<T>>);

/// The shared allocation: the storage, its store key and the store to tell on the last drop.
pub(crate) struct Node<T> {
    data: T,
    /// The key this storage is stored under: the key of the wire bytes it was decoded from, or
    /// the key of its content (a section made by a block change).
    key: u128,
    /// The content key (see `SharedChunks::update`), computed when first needed.
    content: OnceLock<u128>,
    cache: Weak<crate::shared::Inner>,
}

/// What a section is to the store at one address: its whole identity, as the table of shared
/// section arrays compares it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ident {
    /// [`Section::Uniform`].
    Uniform(u16),
    /// Storage stored under this key.
    Keyed(u128),
}

impl<T> Drop for Node<T> {
    fn drop(&mut self) {
        crate::shared::forget(&self.cache, self.key);
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Shared(Arc::clone(&self.0))
    }
}

impl<T> std::ops::Deref for Shared<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        &self.0.data
    }
}

impl<T> Shared<T> {
    /// `true` when both are the same shared allocation.
    #[must_use]
    pub fn ptr_eq(a: &Self, b: &Self) -> bool {
        Arc::ptr_eq(&a.0, &b.0)
    }

    /// Number of handles to this storage. Worlds with the same store also share the section
    /// array of a whole column, so this counts the section arrays (and the sections cloned
    /// out of one) that hold the storage, not the worlds.
    #[must_use]
    pub fn holders(&self) -> usize {
        Arc::strong_count(&self.0)
    }
}

fn share<T>(
    data: T,
    key: u128,
    content: Option<u128>,
    cache: &Weak<crate::shared::Inner>,
) -> (Shared<T>, Weak<Node<T>>) {
    let a = Arc::new(Node {
        data,
        key,
        content: content.map(OnceLock::from).unwrap_or_default(),
        cache: cache.clone(),
    });
    let w = Arc::downgrade(&a);
    (Shared(a), w)
}

/// A store entry: a weak reference to one shared storage and, for storage decoded by a world
/// that counts them (1.8.9, 1.12.2, 1.16.5), its number of blocks that are not raw state 0 (else
/// 0). The count sits in what would be padding, so it takes no memory.
pub(crate) enum WeakSection {
    Bits1(Weak<Node<Packed1>>, u16),
    Bits2(Weak<Node<Packed2>>, u16),
    Bits4(Weak<Node<Packed4>>, u16),
    Bits8(Weak<Node<Packed8>>, u16),
    Direct(Weak<Node<[u16; VOLUME]>>, u16),
}

impl WeakSection {
    /// The count of [`WeakSection`]; right for storage found under a wire key of its world.
    pub(crate) fn non_air(&self) -> u16 {
        match *self {
            WeakSection::Bits1(_, n)
            | WeakSection::Bits2(_, n)
            | WeakSection::Bits4(_, n)
            | WeakSection::Bits8(_, n)
            | WeakSection::Direct(_, n) => n,
        }
    }

    /// The live section, if any world still holds it.
    pub(crate) fn upgrade(&self) -> Option<Section> {
        Some(match self {
            WeakSection::Bits1(w, _) => Section::Shared1(Shared(w.upgrade()?)),
            WeakSection::Bits2(w, _) => Section::Shared2(Shared(w.upgrade()?)),
            WeakSection::Bits4(w, _) => Section::Shared4(Shared(w.upgrade()?)),
            WeakSection::Bits8(w, _) => Section::Shared8(Shared(w.upgrade()?)),
            WeakSection::Direct(w, _) => Section::SharedDirect(Shared(w.upgrade()?)),
        })
    }

    /// `true` when this entry is the storage of `section`.
    pub(crate) fn points_to(&self, section: &Section) -> bool {
        match (self, section) {
            (WeakSection::Bits1(w, _), Section::Shared1(s)) => w.as_ptr() == Arc::as_ptr(&s.0),
            (WeakSection::Bits2(w, _), Section::Shared2(s)) => w.as_ptr() == Arc::as_ptr(&s.0),
            (WeakSection::Bits4(w, _), Section::Shared4(s)) => w.as_ptr() == Arc::as_ptr(&s.0),
            (WeakSection::Bits8(w, _), Section::Shared8(s)) => w.as_ptr() == Arc::as_ptr(&s.0),
            (WeakSection::Direct(w, _), Section::SharedDirect(s)) => {
                w.as_ptr() == Arc::as_ptr(&s.0)
            }
            _ => false,
        }
    }

    /// `true` when no world holds the storage any more.
    pub(crate) fn is_dead(&self) -> bool {
        match self {
            WeakSection::Bits1(w, _) => w.strong_count() == 0,
            WeakSection::Bits2(w, _) => w.strong_count() == 0,
            WeakSection::Bits4(w, _) => w.strong_count() == 0,
            WeakSection::Bits8(w, _) => w.strong_count() == 0,
            WeakSection::Direct(w, _) => w.strong_count() == 0,
        }
    }

    /// Heap bytes of the shared allocation.
    pub(crate) fn storage_bytes(&self) -> usize {
        // Arc header (two counters) + key + content key cell + store pointer + the storage.
        let head = 2 * size_of::<usize>()
            + size_of::<u128>()
            + size_of::<OnceLock<u128>>()
            + size_of::<usize>();
        head + match self {
            WeakSection::Bits1(..) => size_of::<Packed1>(),
            WeakSection::Bits2(..) => size_of::<Packed2>(),
            WeakSection::Bits4(..) => size_of::<Packed4>(),
            WeakSection::Bits8(..) => size_of::<Packed8>(),
            WeakSection::Direct(..) => size_of::<[u16; VOLUME]>(),
        }
    }
}

/// Packed palette indices of one section: `B` bits per block (`W` = `4096 * B / 64` words) and a
/// palette of `P` = `2^B` raw states.
#[derive(Clone)]
pub struct Packed<const B: u32, const W: usize, const P: usize> {
    words: [u64; W],
    palette: [u16; P],
    /// Used palette entries (`1..=P`).
    len: u16,
}

/// 1 bit per block.
pub type Packed1 = Packed<1, 64, 2>;
/// 2 bits per block.
pub type Packed2 = Packed<2, 128, 4>;
/// 4 bits per block.
pub type Packed4 = Packed<4, 256, 16>;
/// 8 bits per block.
pub type Packed8 = Packed<8, 512, 256>;

impl<const B: u32, const W: usize, const P: usize> Packed<B, W, P> {
    const PER_WORD_LOG2: u32 = 6 - B.trailing_zeros();
    const MASK: u64 = (1u64 << B) - 1;

    fn zeroed() -> Box<Self> {
        Box::new(Packed {
            words: [0; W],
            palette: [0; P],
            len: 0,
        })
    }

    /// Palette index of block `i`.
    #[inline]
    fn index(&self, i: usize) -> usize {
        let w = self.words[(i & (VOLUME - 1)) >> Self::PER_WORD_LOG2];
        let shift = (i & ((1 << Self::PER_WORD_LOG2) - 1)) as u32 * B;
        ((w >> shift) & Self::MASK) as usize
    }

    #[inline]
    fn set_index(&mut self, i: usize, p: usize) {
        let wi = (i & (VOLUME - 1)) >> Self::PER_WORD_LOG2;
        let shift = (i & ((1 << Self::PER_WORD_LOG2) - 1)) as u32 * B;
        let w = &mut self.words[wi];
        *w = (*w & !(Self::MASK << shift)) | ((p as u64 & Self::MASK) << shift);
    }

    /// Raw state of block `i`.
    #[inline]
    #[must_use]
    pub fn get(&self, i: usize) -> u16 {
        self.palette[self.index(i) & (P - 1)]
    }

    /// The used palette entries.
    #[must_use]
    pub fn palette(&self) -> &[u16] {
        &self.palette[..usize::from(self.len)]
    }

    /// The palette indices of all blocks, `B` bits each, the lowest bits first, in the order of
    /// [`block_index`].
    #[must_use]
    pub fn words(&self) -> &[u64] {
        &self.words
    }

    /// Palette index of `state`, appending it when there is room.
    fn find_or_insert(&mut self, state: u16) -> Option<usize> {
        let len = usize::from(self.len);
        if let Some(p) = self.palette[..len].iter().position(|&s| s == state) {
            return Some(p);
        }
        if len < P {
            self.palette[len] = state;
            self.len += 1;
            return Some(len);
        }
        None
    }

    /// Storage of ready words and the palette they index (every index below `palette.len()`).
    pub(crate) fn from_words(words: impl Iterator<Item = u64>, palette: &[u16]) -> Box<Self> {
        let mut q = Self::zeroed();
        for (dst, w) in q.words.iter_mut().zip(words) {
            *dst = w;
        }
        q.palette[..palette.len()].copy_from_slice(palette);
        q.len = palette.len() as u16;
        q
    }

    /// Calls `f(i, palette index)` for every block.
    fn for_each_index(&self, mut f: impl FnMut(usize, usize)) {
        let per = 1usize << Self::PER_WORD_LOG2;
        for (wi, &w) in self.words.iter().enumerate() {
            let mut w = w;
            for j in 0..per {
                f(wi * per + j, (w & Self::MASK) as usize);
                w >>= B;
            }
        }
    }

    /// Bitmap of the palette entries some block uses.
    fn used(&self) -> [u64; 4] {
        let mut used = [0u64; 4];
        self.for_each_index(|_, p| used[p >> 6] |= 1 << (p & 63));
        used
    }
}

/// A chunk section (see the module docs). Raw states are global palette ids (1.8.9 and 1.12.2:
/// `id << 4 | meta`), already validated by the decoder.
#[derive(Clone)]
#[non_exhaustive]
pub enum Section {
    /// Every block has this state (an all-air section is `Uniform(0)`).
    Uniform(u16),
    /// Two distinct states.
    Bits1(Box<Packed1>),
    /// Up to 4 distinct states.
    Bits2(Box<Packed2>),
    /// Up to 16 distinct states.
    Bits4(Box<Packed4>),
    /// Up to 256 distinct states.
    Bits8(Box<Packed8>),
    /// More than 256 distinct states: one raw state per block.
    Direct(Box<[u16; VOLUME]>),
    /// [`Section::Bits1`] storage shared through a [`crate::SharedChunks`] store.
    Shared1(Shared<Packed1>),
    /// [`Section::Bits2`] storage shared through a [`crate::SharedChunks`] store.
    Shared2(Shared<Packed2>),
    /// [`Section::Bits4`] storage shared through a [`crate::SharedChunks`] store.
    Shared4(Shared<Packed4>),
    /// [`Section::Bits8`] storage shared through a [`crate::SharedChunks`] store.
    Shared8(Shared<Packed8>),
    /// [`Section::Direct`] storage shared through a [`crate::SharedChunks`] store.
    SharedDirect(Shared<[u16; VOLUME]>),
}

impl std::fmt::Debug for Section {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Section::Uniform(s) => f.debug_tuple("Uniform").field(s).finish(),
            Section::Bits1(p) => f.debug_tuple("Bits1").field(&p.palette()).finish(),
            Section::Bits2(p) => f.debug_tuple("Bits2").field(&p.palette()).finish(),
            Section::Bits4(p) => f.debug_tuple("Bits4").field(&p.palette()).finish(),
            Section::Bits8(p) => f.debug_tuple("Bits8").field(&p.palette()).finish(),
            Section::Direct(_) => f.write_str("Direct"),
            Section::Shared1(p) => f.debug_tuple("Shared1").field(&p.palette()).finish(),
            Section::Shared2(p) => f.debug_tuple("Shared2").field(&p.palette()).finish(),
            Section::Shared4(p) => f.debug_tuple("Shared4").field(&p.palette()).finish(),
            Section::Shared8(p) => f.debug_tuple("Shared8").field(&p.palette()).finish(),
            Section::SharedDirect(_) => f.write_str("SharedDirect"),
        }
    }
}

impl Default for Section {
    fn default() -> Self {
        Section::Uniform(0)
    }
}

/// The data of a [`Section`] ([`Section::storage`]). Blocks are in the order of [`block_index`]:
/// x, then z, then y.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Storage<'a> {
    /// Every block has this state.
    Uniform(u16),
    /// `bits` (1, 2, 4 or 8) per block in `words`, `64 * bits` of them, the lowest bits first: the
    /// index of its state in `palette`.
    Packed {
        /// Bits per block.
        bits: u32,
        /// The states, at most `2^bits` (some may have no block).
        palette: &'a [u16],
        /// The indices, all below `palette.len()`.
        words: &'a [u64],
    },
    /// The state of each block.
    Direct(&'a [u16; VOLUME]),
}

/// Section index of a block: `y << 8 | z << 4 | x` on the low four bits of each coordinate.
#[inline]
#[must_use]
pub const fn block_index(x: i32, y: i32, z: i32) -> usize {
    (((y & 15) << 8) | ((z & 15) << 4) | (x & 15)) as usize
}

impl Section {
    /// Raw state of block `i` ([`block_index`]).
    #[inline(always)]
    #[must_use]
    pub fn get(&self, i: usize) -> u16 {
        match self {
            Section::Uniform(s) => *s,
            Section::Bits4(p) => p.get(i),
            Section::Bits8(p) => p.get(i),
            Section::Bits2(p) => p.get(i),
            Section::Bits1(p) => p.get(i),
            Section::Direct(d) => d[i & (VOLUME - 1)],
            Section::Shared4(p) => p.get(i),
            Section::Shared8(p) => p.get(i),
            Section::Shared2(p) => p.get(i),
            Section::Shared1(p) => p.get(i),
            Section::SharedDirect(d) => d[i & (VOLUME - 1)],
        }
    }

    /// Raw state of the block at `x`, `y`, `z` (the low four bits of each): the same as
    /// `get(block_index(x, y, z))`, but a uniform section answers without computing the index.
    #[inline(always)]
    #[must_use]
    pub fn get_at(&self, x: i32, y: i32, z: i32) -> u16 {
        match self {
            Section::Uniform(s) => *s,
            Section::Bits4(p) => p.get(block_index(x, y, z)),
            Section::Bits8(p) => p.get(block_index(x, y, z)),
            Section::Bits2(p) => p.get(block_index(x, y, z)),
            Section::Bits1(p) => p.get(block_index(x, y, z)),
            Section::Direct(d) => d[block_index(x, y, z)],
            Section::Shared4(p) => p.get(block_index(x, y, z)),
            Section::Shared8(p) => p.get(block_index(x, y, z)),
            Section::Shared2(p) => p.get(block_index(x, y, z)),
            Section::Shared1(p) => p.get(block_index(x, y, z)),
            Section::SharedDirect(d) => d[block_index(x, y, z)],
        }
    }

    /// [`Section::get_at`] for the 1.8.9, 1.12.2 and 1.16.5 worlds: the owned 4-bit storage of
    /// almost every terrain section inline, the other widths and shared storage one call away,
    /// so the read stays small enough to be inlined where blocks are read.
    #[inline(always)]
    pub(crate) fn get_legacy(&self, x: i32, y: i32, z: i32) -> u16 {
        match self {
            Section::Bits4(p) => p.get(block_index(x, y, z)),
            Section::Uniform(s) => *s,
            _ => self.get_other(block_index(x, y, z)),
        }
    }

    #[inline(never)]
    fn get_other(&self, i: usize) -> u16 {
        self.get(i)
    }

    /// Bits per block in memory (0 for uniform, 16 for direct).
    #[must_use]
    pub fn bits(&self) -> u32 {
        match self {
            Section::Uniform(_) => 0,
            Section::Bits1(_) | Section::Shared1(_) => 1,
            Section::Bits2(_) | Section::Shared2(_) => 2,
            Section::Bits4(_) | Section::Shared4(_) => 4,
            Section::Bits8(_) | Section::Shared8(_) => 8,
            Section::Direct(_) | Section::SharedDirect(_) => 16,
        }
    }

    /// The stored data as it is, owned or shared: for encoders that copy it instead of reading
    /// 4096 blocks.
    #[must_use]
    pub fn storage(&self) -> Storage<'_> {
        fn packed<const B: u32, const W: usize, const P: usize>(
            p: &Packed<B, W, P>,
        ) -> Storage<'_> {
            Storage::Packed {
                bits: B,
                palette: p.palette(),
                words: p.words(),
            }
        }
        match self {
            Section::Uniform(s) => Storage::Uniform(*s),
            Section::Bits1(p) => packed(p),
            Section::Bits2(p) => packed(p),
            Section::Bits4(p) => packed(p),
            Section::Bits8(p) => packed(p),
            Section::Direct(d) => Storage::Direct(d),
            Section::Shared1(p) => packed(p),
            Section::Shared2(p) => packed(p),
            Section::Shared4(p) => packed(p),
            Section::Shared8(p) => packed(p),
            Section::SharedDirect(d) => Storage::Direct(d),
        }
    }

    /// `true` when the storage is shared through a [`crate::SharedChunks`] store (one of the
    /// `Shared*` variants).
    #[must_use]
    pub fn is_shared(&self) -> bool {
        matches!(
            self,
            Section::Shared1(_)
                | Section::Shared2(_)
                | Section::Shared4(_)
                | Section::Shared8(_)
                | Section::SharedDirect(_)
        )
    }

    /// `true` when every block is raw state 0 (air).
    #[must_use]
    pub fn is_all_air(&self) -> bool {
        matches!(self, Section::Uniform(0))
    }

    /// Heap bytes owned by this section. Shared storage is not owned by one section and counts
    /// 0 here ([`crate::SharedChunks::heap_bytes`] counts it once).
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        match self {
            Section::Uniform(_)
            | Section::Shared1(_)
            | Section::Shared2(_)
            | Section::Shared4(_)
            | Section::Shared8(_)
            | Section::SharedDirect(_) => 0,
            Section::Bits1(_) => size_of::<Packed1>(),
            Section::Bits2(_) => size_of::<Packed2>(),
            Section::Bits4(_) => size_of::<Packed4>(),
            Section::Bits8(_) => size_of::<Packed8>(),
            Section::Direct(_) => size_of::<[u16; VOLUME]>(),
        }
    }

    /// `true` when `f` holds for a raw state this section may hold: the uniform state, a
    /// palette entry (an entry no block uses any more counts too) or a direct block. Cheap for
    /// paletted sections (at most 256 entries).
    pub fn any_state(&self, f: impl Fn(u16) -> bool) -> bool {
        let states = match self {
            Section::Uniform(s) => std::slice::from_ref(s),
            Section::Bits1(p) => p.palette(),
            Section::Bits2(p) => p.palette(),
            Section::Bits4(p) => p.palette(),
            Section::Bits8(p) => p.palette(),
            Section::Direct(d) => &d[..],
            Section::Shared1(p) => p.palette(),
            Section::Shared2(p) => p.palette(),
            Section::Shared4(p) => p.palette(),
            Section::Shared8(p) => p.palette(),
            Section::SharedDirect(d) => &d[..],
        };
        states.iter().any(|&s| f(s))
    }

    /// Calls `f(index, raw_state)` for every block, in index order.
    pub fn for_each(&self, mut f: impl FnMut(usize, u16)) {
        match self {
            Section::Uniform(s) => (0..VOLUME).for_each(|i| f(i, *s)),
            Section::Bits1(p) => p.for_each_index(|i, k| f(i, p.palette[k])),
            Section::Bits2(p) => p.for_each_index(|i, k| f(i, p.palette[k])),
            Section::Bits4(p) => p.for_each_index(|i, k| f(i, p.palette[k])),
            Section::Bits8(p) => p.for_each_index(|i, k| f(i, p.palette[k])),
            Section::Direct(d) => d.iter().enumerate().for_each(|(i, &s)| f(i, s)),
            Section::Shared1(p) => p.for_each_index(|i, k| f(i, p.palette[k])),
            Section::Shared2(p) => p.for_each_index(|i, k| f(i, p.palette[k])),
            Section::Shared4(p) => p.for_each_index(|i, k| f(i, p.palette[k])),
            Section::Shared8(p) => p.for_each_index(|i, k| f(i, p.palette[k])),
            Section::SharedDirect(d) => d.iter().enumerate().for_each(|(i, &s)| f(i, s)),
        }
    }

    /// Moves boxed storage behind an `Arc` for a store (`non_air`: see [`WeakSection`]); a
    /// uniform section is handed back.
    pub(crate) fn into_shared(
        self,
        key: u128,
        content: Option<u128>,
        non_air: u16,
        cache: Weak<crate::shared::Inner>,
    ) -> Result<(Section, WeakSection), Section> {
        Ok(match self {
            Section::Bits1(b) => {
                let (s, w) = share(*b, key, content, &cache);
                (Section::Shared1(s), WeakSection::Bits1(w, non_air))
            }
            Section::Bits2(b) => {
                let (s, w) = share(*b, key, content, &cache);
                (Section::Shared2(s), WeakSection::Bits2(w, non_air))
            }
            Section::Bits4(b) => {
                let (s, w) = share(*b, key, content, &cache);
                (Section::Shared4(s), WeakSection::Bits4(w, non_air))
            }
            Section::Bits8(b) => {
                let (s, w) = share(*b, key, content, &cache);
                (Section::Shared8(s), WeakSection::Bits8(w, non_air))
            }
            Section::Direct(b) => {
                let (s, w) = share(*b, key, content, &cache);
                (Section::SharedDirect(s), WeakSection::Direct(w, non_air))
            }
            other => return Err(other),
        })
    }

    /// The identity of this section in the store at `store`: `None` for owned storage and for
    /// storage shared through another store.
    pub(crate) fn ident(&self, store: *const crate::shared::Inner) -> Option<Ident> {
        macro_rules! node {
            ($p:expr) => {
                (std::ptr::eq($p.0.cache.as_ptr(), store)).then_some(Ident::Keyed($p.0.key))
            };
        }
        match self {
            Section::Uniform(u) => Some(Ident::Uniform(*u)),
            Section::Shared1(p) => node!(p),
            Section::Shared2(p) => node!(p),
            Section::Shared4(p) => node!(p),
            Section::Shared8(p) => node!(p),
            Section::SharedDirect(p) => node!(p),
            _ => None,
        }
    }

    /// The content key cell of storage shared through the store at `store`.
    pub(crate) fn content_cell(
        &self,
        store: *const crate::shared::Inner,
    ) -> Option<&OnceLock<u128>> {
        macro_rules! node {
            ($p:expr) => {
                (std::ptr::eq($p.0.cache.as_ptr(), store)).then_some(&$p.0.content)
            };
        }
        match self {
            Section::Shared1(p) => node!(p),
            Section::Shared2(p) => node!(p),
            Section::Shared4(p) => node!(p),
            Section::Shared8(p) => node!(p),
            Section::SharedDirect(p) => node!(p),
            _ => None,
        }
    }

    /// Number of handles to shared storage (`None` for the other variants).
    pub(crate) fn shared_holders(&self) -> Option<usize> {
        match self {
            Section::Shared1(p) => Some(p.holders()),
            Section::Shared2(p) => Some(p.holders()),
            Section::Shared4(p) => Some(p.holders()),
            Section::Shared8(p) => Some(p.holders()),
            Section::SharedDirect(p) => Some(p.holders()),
            _ => None,
        }
    }

    /// Changes one block of shared storage in place and gives it a new key. Only when this is
    /// the one handle to the storage and no store entry points at it (`Arc::get_mut`), and the
    /// change fits the storage as it is (the palette has `state` or room for it). Returns the
    /// store entry for the new key; `None` (nothing changed) otherwise.
    pub(crate) fn set_sole(&mut self, i: usize, state: u16, key: u128) -> Option<WeakSection> {
        let i = i & (VOLUME - 1);
        macro_rules! packed {
            ($p:expr, $v:ident) => {{
                let n = Arc::get_mut(&mut $p.0)?;
                let k = n.data.find_or_insert(state)?;
                n.data.set_index(i, k);
                n.key = key;
                n.content = OnceLock::from(key);
                Some(WeakSection::$v(Arc::downgrade(&$p.0), 0))
            }};
        }
        match self {
            Section::Shared1(p) => packed!(p, Bits1),
            Section::Shared2(p) => packed!(p, Bits2),
            Section::Shared4(p) => packed!(p, Bits4),
            Section::Shared8(p) => packed!(p, Bits8),
            Section::SharedDirect(p) => {
                let n = Arc::get_mut(&mut p.0)?;
                n.data[i] = state;
                n.key = key;
                n.content = OnceLock::from(key);
                Some(WeakSection::Direct(Arc::downgrade(&p.0), 0))
            }
            _ => None,
        }
    }

    /// A copy with owned storage (shared storage is copied into the matching boxed variant).
    pub(crate) fn to_owned_storage(&self) -> Section {
        let mut s = self.clone();
        s.unshare();
        s
    }

    /// Copy on write: replaces shared storage with an owned copy (no-op otherwise).
    fn unshare(&mut self) {
        let owned = match self {
            Section::Shared1(p) => Section::Bits1(Box::new((**p).clone())),
            Section::Shared2(p) => Section::Bits2(Box::new((**p).clone())),
            Section::Shared4(p) => Section::Bits4(Box::new((**p).clone())),
            Section::Shared8(p) => Section::Bits8(Box::new((**p).clone())),
            Section::SharedDirect(d) => Section::Direct(Box::new(**d)),
            _ => return,
        };
        // The shared handle is dropped here, outside any store lock.
        *self = owned;
    }

    /// Sets block `i` to `state`; returns the previous state.
    pub fn set(&mut self, i: usize, state: u16) -> u16 {
        let i = i & (VOLUME - 1);
        let old = self.get(i);
        if old == state {
            return old;
        }
        macro_rules! packed {
            ($p:expr, $next:ident) => {{
                if let Some(k) = $p.find_or_insert(state) {
                    $p.set_index(i, k);
                    return old;
                }
                // Full: drop unused entries, else widen.
                if let Some(s) = compact(&**$p) {
                    *self = s;
                } else {
                    *self = $next(&**$p);
                }
                self.set(i, state);
                return old;
            }};
        }
        match self {
            Section::Uniform(u) => {
                let mut p = Packed1::zeroed();
                p.palette = [*u, state];
                p.len = 2;
                p.set_index(i, 1);
                *self = Section::Bits1(p);
            }
            Section::Bits1(p) => packed!(p, widen1),
            Section::Bits2(p) => packed!(p, widen2),
            Section::Bits4(p) => packed!(p, widen4),
            Section::Bits8(p) => packed!(p, widen8),
            Section::Direct(d) => d[i] = state,
            Section::Shared1(_)
            | Section::Shared2(_)
            | Section::Shared4(_)
            | Section::Shared8(_)
            | Section::SharedDirect(_) => {
                self.unshare();
                self.set(i, state);
            }
        }
        old
    }
}

/// Re-packs `p` without its unused palette entries; `None` when every entry is used.
fn compact<const B: u32, const W: usize, const P: usize>(p: &Packed<B, W, P>) -> Option<Section> {
    let used = p.used();
    let n: u32 = used.iter().map(|w| w.count_ones()).sum();
    if n as usize >= usize::from(p.len) {
        return None;
    }
    let mut palette = [0u16; 256];
    let mut remap = [0u8; 256];
    let mut k = 0usize;
    for e in 0..usize::from(p.len) {
        if used[e >> 6] & (1 << (e & 63)) != 0 {
            remap[e] = k as u8;
            palette[k] = p.palette[e];
            k += 1;
        }
    }
    let mut idx = [0u8; VOLUME];
    p.for_each_index(|i, e| idx[i] = remap[e]);
    Some(build_from_buffer(&palette[..k], &idx))
}

fn widen1(p: &Packed1) -> Section {
    Section::Bits2(repack(p))
}
fn widen2(p: &Packed2) -> Section {
    Section::Bits4(repack(p))
}
fn widen4(p: &Packed4) -> Section {
    Section::Bits8(repack(p))
}
fn widen8(p: &Packed8) -> Section {
    let mut d = Box::new([0u16; VOLUME]);
    p.for_each_index(|i, k| d[i] = p.palette[k]);
    Section::Direct(d)
}

/// Copies `p` into a wider packing with the same palette.
fn repack<
    const B: u32,
    const W: usize,
    const P: usize,
    const B2: u32,
    const W2: usize,
    const P2: usize,
>(
    p: &Packed<B, W, P>,
) -> Box<Packed<B2, W2, P2>> {
    let mut q = Packed::<B2, W2, P2>::zeroed();
    q.palette[..usize::from(p.len)].copy_from_slice(p.palette());
    q.len = p.len;
    p.for_each_index(|i, k| q.set_index(i, k));
    q
}

/// Builds the smallest section for `palette` (at most 256 distinct states) from palette indices.
pub(crate) fn build_from_buffer(palette: &[u16], idx: &[u8; VOLUME]) -> Section {
    fn mk<const B: u32, const W: usize, const P: usize>(
        palette: &[u16],
        idx: &[u8; VOLUME],
    ) -> Box<Packed<B, W, P>> {
        let mut q = Packed::<B, W, P>::zeroed();
        q.palette[..palette.len()].copy_from_slice(palette);
        q.len = palette.len() as u16;
        let per = VOLUME / W;
        for (w, chunk) in q.words.iter_mut().zip(idx.chunks_exact(per)) {
            let mut x = 0u64;
            for (j, &k) in chunk.iter().enumerate() {
                x |= u64::from(k) << (j as u32 * B);
            }
            *w = x;
        }
        q
    }
    match palette.len() {
        0 => Section::Uniform(0),
        1 => Section::Uniform(palette[0]),
        2 => Section::Bits1(mk(palette, idx)),
        3..=4 => Section::Bits2(mk(palette, idx)),
        5..=16 => Section::Bits4(mk(palette, idx)),
        _ => Section::Bits8(mk(palette, idx)),
    }
}

/// Unpacks `sb`-bit big-endian wire indices into `out` (values above 255 are truncated: only
/// used for widths up to 8).
fn unpack_indices(data: &[u8], sb: u32, out: &mut [u8; VOLUME]) {
    let per = (64 / sb) as usize;
    let mask = (1u64 << sb) - 1;
    for (chunk, b) in out.chunks_mut(per).zip(data.as_chunks::<8>().0) {
        let mut x = u64::from_be_bytes(*b);
        for o in chunk {
            *o = (x & mask) as u8;
            x >>= sb;
        }
    }
}

/// Whether each of the [`VOLUME`] values of a wire container (`bits` per value, big-endian longs) is
/// below `end`. Adds `2^bits - end` to every second value of a word at once: what is not below
/// `end` carries into the place above it, which the masking emptied.
pub(crate) fn all_below(data: &[u8], bits: u32, end: usize) -> bool {
    let space = 1u64 << bits;
    let Some(add) = space.checked_sub(end as u64).filter(|&a| a > 0) else {
        return true;
    };
    let per = 64 / bits;
    let (mut low, mut adds, mut carries) = (0u64, 0u64, 0u64);
    for at in (0..per).step_by(2).map(|k| k * bits) {
        low |= (space - 1) << at;
        adds |= add << at;
        carries |= space << at;
    }
    // Bits above the last value of a word, and the values after the last one, are not read.
    let used = |values: u32| u64::MAX >> (64 - values * bits);
    let words = data.as_chunks::<8>().0;
    let last = VOLUME / per as usize;
    let mut over = 0u64;
    let mut check = |w: u64| over |= ((w & low) + adds) | (((w >> bits) & low) + adds);
    for w in &words[..last] {
        check(u64::from_be_bytes(*w) & used(per));
    }
    let rest = (VOLUME % per as usize) as u32;
    if rest > 0 {
        // The places after the last value read as 0, which is below `end` unless `end` is 0.
        check(u64::from_be_bytes(words[last]) & used(rest));
    }
    over & carries == 0
}

/// Why a paletted container was rejected.
pub(crate) type BuildError = &'static str;

/// Builds sections from wire containers.
pub(crate) struct Builder {
    /// Number of block states (raw ids are below it).
    state_space: usize,
}

thread_local! {
    /// The builders' scratch table: `state -> new palette index + 1` (0 = not seen, and all 0
    /// between two builds). One per thread instead of one per world: it is as large as the
    /// state space (two bytes per block state) and only the less common wire layouts use it.
    static LOOKUP: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
}

/// Runs `f` on the thread's scratch table, `space` entries long.
fn with_lookup<R>(space: usize, f: impl FnOnce(&mut [u16]) -> R) -> R {
    LOOKUP.with_borrow_mut(|v| {
        if v.len() < space {
            v.resize(space, 0);
        }
        f(&mut v[..space])
    })
}

/// One block container as read from the wire: storage bits, palette (validated raw states) and
/// the big-endian long array.
pub(crate) struct WireBlocks<'a> {
    /// Bits per entry in the long array (4..=8 for indirect, the global width for direct).
    pub storage_bits: u32,
    /// Indirect palette (`None` for direct data).
    pub palette: Option<&'a [u16]>,
    /// Big-endian longs (`ceil(4096 / (64 / storage_bits))` of them).
    pub data: &'a [u8],
}

impl Builder {
    pub(crate) fn new(state_space: usize) -> Self {
        Builder { state_space }
    }

    /// Builds a section from an indirect or direct wire container.
    pub(crate) fn build(&mut self, w: &WireBlocks<'_>) -> Result<Section, BuildError> {
        let sb = w.storage_bits;
        let per = (64 / sb) as usize;
        let mask = (1u64 << sb) - 1;
        let words = || {
            w.data
                .as_chunks::<8>()
                .0
                .iter()
                .map(|b| u64::from_be_bytes(*b))
        };
        match w.palette {
            Some(pal) => {
                let len = pal.len();
                if sb == 4 && len >= 5 {
                    // The common case: the wire packing is the target packing. Copy, check the
                    // indices against the palette (SWAR: one add per nibble lane), and notice a
                    // section whose blocks all use one entry.
                    let mut q = Packed4::zeroed();
                    let lo = 0x0F0F_0F0F_0F0F_0F0Fu64;
                    let k = (0x80 - len as u64) * 0x0101_0101_0101_0101;
                    let mut bad = 0u64;
                    for (dst, word) in q.words.iter_mut().zip(words()) {
                        *dst = word;
                        bad |= ((word & lo) + k) | (((word >> 4) & lo) + k);
                    }
                    if len < 16 && bad & 0x8080_8080_8080_8080 != 0 {
                        return Err("palette index past the palette");
                    }
                    let first = q.words[0] & 15;
                    if q.words.iter().all(|&x| x == first * 0x1111_1111_1111_1111) {
                        return Ok(Section::Uniform(pal[first as usize]));
                    }
                    q.palette[..len].copy_from_slice(pal);
                    q.len = len as u16;
                    return Ok(Section::Bits4(q));
                }
                if sb == 8 && len > 16 {
                    let max = w.data[..VOLUME].iter().copied().max().unwrap_or(0);
                    if usize::from(max) >= len {
                        return Err("palette index past the palette");
                    }
                    let mut q = Packed8::zeroed();
                    for (dst, word) in q.words.iter_mut().zip(words()) {
                        *dst = word;
                    }
                    q.palette[..len].copy_from_slice(pal);
                    q.len = len as u16;
                    return Ok(Section::Bits8(q));
                }
                if sb == 4 {
                    // Small palette: a section whose blocks all use one entry is common (flat
                    // layers, and palettes the server never shrinks after edits).
                    let first = u64::from_be_bytes(w.data[..8].try_into().unwrap_or([0; 8])) & 15;
                    let pat = first * 0x1111_1111_1111_1111;
                    if (first as usize) < len && words().all(|x| x == pat) {
                        return Ok(Section::Uniform(pal[first as usize]));
                    }
                }
                // Small palettes and 5 - 7 bit storage: unpack, keep only the used entries
                // (duplicate palette ids merge too), pack at the smallest width.
                let mut idx = [0u8; VOLUME];
                unpack_indices(w.data, sb, &mut idx);
                let mut used = [false; 256];
                for &k in &idx {
                    used[usize::from(k)] = true;
                }
                if used[len..].iter().any(|&u| u) {
                    return Err("palette index past the palette");
                }
                let mut palette = [0u16; 256];
                let mut remap = [0u8; 256];
                let k = with_lookup(self.state_space, |lookup| {
                    let mut k = 0usize;
                    for (e, &s) in pal.iter().enumerate() {
                        if !used[e] {
                            continue;
                        }
                        let slot = &mut lookup[usize::from(s)];
                        if *slot == 0 {
                            palette[k] = s;
                            k += 1;
                            *slot = k as u16;
                        }
                        remap[e] = (*slot - 1) as u8;
                    }
                    for &s in &palette[..k] {
                        lookup[usize::from(s)] = 0;
                    }
                    k
                });
                for i in &mut idx {
                    *i = remap[usize::from(*i)];
                }
                Ok(build_from_buffer(&palette[..k], &idx))
            }
            None => {
                // Global ids: build a palette of the distinct states.
                let space = self.state_space;
                let mut states = Box::new([0u16; VOLUME]);
                let mut i = 0usize;
                'outer: for word in words() {
                    let mut x = word;
                    for _ in 0..per {
                        if i == VOLUME {
                            break 'outer;
                        }
                        let v = (x & mask) as usize;
                        if v >= space {
                            return Err("global palette id is not a block state");
                        }
                        states[i] = v as u16;
                        x >>= sb;
                        i += 1;
                    }
                }
                let mut palette = Vec::new();
                let mut idx = Box::new([0u16; VOLUME]);
                with_lookup(space, |lookup| {
                    for (dst, &s) in idx.iter_mut().zip(states.iter()) {
                        let slot = &mut lookup[usize::from(s)];
                        if *slot == 0 {
                            palette.push(s);
                            *slot = palette.len() as u16;
                        }
                        *dst = *slot - 1;
                    }
                    for &s in &palette {
                        lookup[usize::from(s)] = 0;
                    }
                });
                if palette.len() > 256 {
                    return Ok(Section::Direct(states));
                }
                let mut small = [0u8; VOLUME];
                for (d, &k) in small.iter_mut().zip(idx.iter()) {
                    *d = k as u8;
                }
                Ok(build_from_buffer(&palette, &small))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn be(words: &[u64]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_be_bytes()).collect()
    }

    fn pack(bits: u32, vals: &[u32]) -> Vec<u8> {
        be(&crate::packed::pack(bits, vals))
    }

    fn check(s: &Section, expect: &[u16]) {
        for (i, &e) in expect.iter().enumerate() {
            assert_eq!(s.get(i), e, "index {i} in {s:?}");
            // Coordinates with any high bits: only the low four of each count.
            let (x, y, z) = (i as i32 & 15, (i as i32 >> 8) & 15, (i as i32 >> 4) & 15);
            assert_eq!(s.get_at(x - 32, y + 4096, z + 16), e);
            assert_eq!(block_index(x - 32, y + 4096, z + 16), i);
        }
        let mut n = 0;
        s.for_each(|i, v| {
            assert_eq!(v, expect[i]);
            n += 1;
        });
        assert_eq!(n, VOLUME);
    }

    #[test]
    fn widths_follow_distinct_states() {
        let mut b = Builder::new(30000);
        for (distinct, bits) in [
            (1, 0),
            (2, 1),
            (3, 2),
            (4, 2),
            (5, 4),
            (16, 4),
            (17, 8),
            (256, 8),
        ] {
            let sb = if distinct <= 16 { 4 } else { 8 };
            let pal: Vec<u16> = (0..distinct as u16).map(|k| k * 7 + 3).collect();
            let idx: Vec<u32> = (0..VOLUME as u32)
                .map(|i| (i.wrapping_mul(2_654_435_761) >> 7) % distinct)
                .collect();
            let idx: Vec<u32> = idx
                .iter()
                .enumerate()
                .map(|(i, &k)| if i < distinct as usize { i as u32 } else { k })
                .collect();
            let data = pack(sb, &idx);
            let s = b
                .build(&WireBlocks {
                    storage_bits: sb,
                    palette: Some(&pal),
                    data: &data,
                })
                .unwrap();
            assert_eq!(s.bits(), bits, "{distinct}");
            let expect: Vec<u16> = idx.iter().map(|&k| pal[k as usize]).collect();
            check(&s, &expect);
        }
        LOOKUP.with_borrow(|v| assert!(v.len() >= 30000 && v.iter().all(|&x| x == 0)));
    }

    #[test]
    fn unused_entries_and_errors() {
        let mut b = Builder::new(100);
        // palette of 10, only entries 3 and 7 used: kept as sent (no scan for 5+ entries)
        let pal: Vec<u16> = (10..20).collect();
        let idx: Vec<u32> = (0..VOLUME as u32)
            .map(|i| if i % 3 == 0 { 3 } else { 7 })
            .collect();
        let s = b
            .build(&WireBlocks {
                storage_bits: 4,
                palette: Some(&pal),
                data: &pack(4, &idx),
            })
            .unwrap();
        assert_eq!(s.bits(), 4);
        check(
            &s,
            &idx.iter().map(|&k| pal[k as usize]).collect::<Vec<_>>(),
        );
        // palette of 3 with 2 used -> 1 bit; palette of 6 all blocks one entry -> uniform
        let pal3: Vec<u16> = vec![5, 6, 7];
        let idx: Vec<u32> = (0..VOLUME as u32)
            .map(|i| if i % 5 == 0 { 0 } else { 2 })
            .collect();
        let s = b
            .build(&WireBlocks {
                storage_bits: 4,
                palette: Some(&pal3),
                data: &pack(4, &idx),
            })
            .unwrap();
        assert_eq!(s.bits(), 1);
        check(
            &s,
            &idx.iter().map(|&k| pal3[k as usize]).collect::<Vec<_>>(),
        );
        let s = b
            .build(&WireBlocks {
                storage_bits: 4,
                palette: Some(&pal[..6]),
                data: &pack(4, &vec![4; VOLUME]),
            })
            .unwrap();
        assert!(matches!(s, Section::Uniform(14)), "{s:?}");
        // index past the palette
        let idx = vec![12u32; VOLUME];
        assert!(
            b.build(&WireBlocks {
                storage_bits: 4,
                palette: Some(&pal),
                data: &pack(4, &idx)
            })
            .is_err()
        );
        // direct data with an id outside the state space
        let idx = vec![150u32; VOLUME];
        assert!(
            b.build(&WireBlocks {
                storage_bits: 15,
                palette: None,
                data: &pack(15, &idx)
            })
            .is_err()
        );
        // direct data, 300 distinct -> Direct; 3 distinct -> Bits2
        let idx: Vec<u32> = (0..VOLUME as u32).map(|i| i % 3).collect();
        let s = b
            .build(&WireBlocks {
                storage_bits: 15,
                palette: None,
                data: &pack(15, &idx),
            })
            .unwrap();
        assert_eq!(s.bits(), 2);
        let mut b = Builder::new(1000);
        let idx: Vec<u32> = (0..VOLUME as u32).map(|i| i % 300).collect();
        let s = b
            .build(&WireBlocks {
                storage_bits: 15,
                palette: None,
                data: &pack(15, &idx),
            })
            .unwrap();
        assert_eq!(s.bits(), 16);
        check(&s, &idx.iter().map(|&k| k as u16).collect::<Vec<_>>());
    }

    /// [`all_below`] against reading value by value, with garbage in the bits no value uses.
    #[test]
    fn all_below_finds_every_value() {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut rng = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for bits in 1..=17u32 {
            let per = (64 / bits) as usize;
            for end in [
                0,
                1,
                2,
                3,
                5,
                9,
                16,
                68,
                200,
                256,
                1 << (bits - 1),
                1 << bits,
            ] {
                // One value too large at a time, or none.
                for bad in [None, Some(0), Some(1), Some(per - 1), Some(VOLUME - 1)] {
                    let mut words: Vec<u64> =
                        (0..VOLUME.div_ceil(per)).map(|_| rng() << 1 | 1).collect();
                    for i in 0..VOLUME {
                        let v = if bad == Some(i) {
                            end as u64
                        } else {
                            rng() % end.max(1) as u64
                        };
                        let at = (i % per) as u32 * bits;
                        let w = &mut words[i / per];
                        *w &= !(((1u64 << bits) - 1) << at);
                        *w |= (v & ((1u64 << bits) - 1)) << at;
                    }
                    let naive = (0..VOLUME).all(|i| {
                        let v = words[i / per] >> ((i % per) as u32 * bits);
                        ((v & ((1u64 << bits) - 1)) as usize) < end
                    });
                    let got = all_below(&be(&words), bits, end);
                    assert_eq!(got, naive, "bits {bits} end {end} bad {bad:?}");
                }
            }
        }
    }

    #[test]
    fn set_widens_and_compacts() {
        let mut s = Section::Uniform(1);
        let mut expect = vec![1u16; VOLUME];
        for (i, e) in expect.iter_mut().enumerate() {
            let v = (i % 400) as u16;
            *e = v;
            assert_eq!(s.set(i, v), 1);
        }
        assert_eq!(s.bits(), 16);
        check(&s, &expect);
        // compaction keeps a 1-bit section when states cycle through one block
        let mut s = Section::Uniform(1);
        for v in 2..1000u16 {
            s.set(0, v);
        }
        assert!(s.bits() <= 2, "{s:?}");
        assert_eq!((s.get(0), s.get(1)), (999, 1));
        // back to uniform content (still packed, reads right)
        s.set(0, 1);
        assert_eq!(s.get(0), 1);
    }
}
