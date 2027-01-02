//! The interpreter: enough of a Java machine to run the client's own builders of models and animations.
//!
//! It runs the classes its [`Policy`] picks. Everything else is either known to [`super::natives`] (the
//! collections, maths) or *unknown*: a value that spreads through whatever is computed from it, and that
//! only matters when it gets into something the caller reads. So a constructor may well fetch the font,
//! the block atlas and a logger on its way to the model.
//!
//! Differences to a real machine, all harmless for code that only builds tables:
//! - a class is initialised when one of its fields is used or an object of it made, not when a static
//!   method is called, and a failing initialiser keeps what it has done so far;
//! - an exception ends the call, no handler is looked for;
//! - reading from null or behind the end of an array gives an unknown value, writing there does nothing;
//! - a jump that depends on an unknown value goes as if it was 0, false, until that looks like a loop
//!   without an end.
//!
//! Steps, depth (of methods and of function objects) and memory have limits, so a damaged jar gives an error.
//! They do not stop everything that was made to get past them: a string is made before it is paid for. What is
//! downloaded is checked by its SHA-1; a jar somebody configures is theirs to trust.

use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use super::class::{ClassFile, Code, Const, ENUM, Member, STATIC, signature};
use super::natives;

/// The depth of calls it goes down to; a function object that runs a method counts twice. Needs a stack of
/// [`STACK`] bytes. The clients from 1.8.9 to 26.4.1 get to 15 at most.
const MAX_DEPTH: usize = 200;
/// Stack for the thread this runs on.
pub const STACK: usize = 64 << 20;
/// Longest line of superclasses it follows.
const MAX_ANCESTORS: usize = 32;
/// Most interfaces and superclasses it looks at for one member.
const MAX_LOOKUP: usize = 256;
/// How often one jump of a call that hangs on an unknown value goes the way of 0.
const MAX_DOUBTS: u32 = 8;
/// Longest class file it reads (the longest of the client's that matter has 200 KB).
const MAX_CLASS: usize = 4 << 20;

/// Index into the objects of a [`Vm`].
pub type Ref = usize;
/// Index into its classes.
pub type ClassId = usize;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    Null,
    /// Also boolean, byte, char and short; boxes are not told from what is in them.
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Ref(Ref),
    /// Not known: comes from something that is not run.
    Unknown,
    /// An unknown long or double (these take two places on the stack for some instructions).
    UnknownWide,
}

use Value::{Double, Float, Int, Long, Null, Unknown, UnknownWide};

impl Value {
    #[must_use]
    pub fn is_unknown(self) -> bool {
        matches!(self, Unknown | UnknownWide)
    }

    fn is_wide(self) -> bool {
        matches!(self, Long(_) | Double(_) | UnknownWide)
    }

    /// Any number as a float; `None` for what is not one.
    #[must_use]
    pub fn number(self) -> Option<f32> {
        match self {
            Int(v) => Some(v as f32),
            Long(v) => Some(v as f32),
            Float(v) => Some(v),
            Double(v) => Some(v as f32),
            _ => None,
        }
    }

    #[must_use]
    pub fn int(self) -> Option<i32> {
        match self {
            Int(v) => Some(v),
            _ => None,
        }
    }
}

/// What a method of this return type gives when nobody knows.
#[must_use]
pub fn unknown(desc: &str) -> Value {
    match desc.as_bytes().first() {
        Some(b'J' | b'D') => UnknownWide,
        _ => Unknown,
    }
}

fn zero(desc: &str) -> Value {
    match desc.as_bytes().first() {
        Some(b'J') => Long(0),
        Some(b'D') => Double(0.0),
        Some(b'F') => Float(0.0),
        Some(b'L' | b'[') => Null,
        _ => Int(0),
    }
}

/// A method reference or lambda, with the values it has caught.
#[derive(Debug, Clone, PartialEq)]
pub struct Lambda {
    pub kind: u8,
    pub target: Member,
    pub bound: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Object {
    /// Of a class that is run. Enum constants have their name and number.
    Instance {
        class: ClassId,
        fields: Vec<Value>,
        constant: Option<(Rc<str>, i32)>,
    },
    /// Of a class that is not, with what its constructor was given.
    Opaque {
        class: Rc<str>,
        args: Vec<Value>,
    },
    /// A static field of a class that is not run: always the same object.
    Symbol {
        owner: Rc<str>,
        name: Rc<str>,
    },
    Class(Rc<str>),
    Text(Rc<str>),
    Builder(String),
    Array(Vec<Value>),
    /// Also streams and optionals.
    List(Vec<Value>),
    Set(Vec<Value>),
    /// In the order things were put in.
    Map(Vec<(Value, Value)>),
    Entry(Value, Value),
    Iterator(Vec<Value>, usize),
    Lambda(Rc<Lambda>),
    /// java.util.Random and the client's own copies of it.
    Random(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FaultKind {
    /// An exception of this class.
    Thrown(String),
    /// Code no compiler makes, or an instruction that is not known.
    Bad(&'static str),
    Steps,
    Depth,
    Memory,
}

/// Why a call came to no end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub kind: FaultKind,
    /// The method it happened in.
    pub at: String,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            FaultKind::Thrown(what) => write!(f, "{what} in {}", self.at),
            FaultKind::Bad(what) => write!(f, "{what} in {}", self.at),
            FaultKind::Steps => write!(f, "too many steps in {}", self.at),
            FaultKind::Depth => write!(f, "calls too deep in {}", self.at),
            FaultKind::Memory => write!(f, "too much memory in {}", self.at),
        }
    }
}

impl From<FaultKind> for Fault {
    fn from(kind: FaultKind) -> Fault {
        let at = String::new();
        Fault { kind, at }
    }
}

pub type Run<T> = Result<T, Fault>;

fn bad<T>(what: &'static str) -> Run<T> {
    Err(FaultKind::Bad(what).into())
}

/// Which classes are run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    Yes,
    /// Only when it is an enum: its constants are of use.
    Enum,
    No,
    /// Nor any class that extends it.
    Never,
}

/// Goes before a method of the jar: `None` lets it have its way.
pub type Hook = Rc<dyn Fn(&mut Vm<'_>, &Member, &[Value]) -> Run<Option<Value>>>;

/// A class that is run.
#[derive(Debug)]
pub struct Class {
    pub file: ClassFile,
    pub superclass: Option<ClassId>,
    /// For each field of `file` its place in `statics` or in an object's fields.
    places: Vec<usize>,
    /// Fields of an object, those of the superclasses first.
    size: usize,
    statics: Vec<Value>,
    started: bool,
    calls: HashMap<u16, Rc<Call>>,
    fields: HashMap<(u16, bool), Rc<Access>>,
    /// Strings and classes among its constants.
    loaded: HashMap<u16, Value>,
}

/// A method as an instruction names it.
#[derive(Debug)]
struct Call {
    member: Member,
    params: usize,
}

/// A field as an instruction names it, and where it is.
#[derive(Debug)]
struct Access {
    member: Member,
    /// Class and place.
    found: Option<(ClassId, usize)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    Static,
    /// Exactly this method: constructors, private methods, `super`.
    Special,
    /// The object's own.
    Virtual,
}

struct Frame {
    class: ClassId,
    code: Rc<Code>,
    /// Of the instruction that is run.
    at: usize,
    next: usize,
    stack: Vec<Value>,
    locals: Vec<Value>,
    /// How often a jump did not know where to go.
    doubts: HashMap<usize, u32>,
}

impl Frame {
    fn u8(&mut self) -> Run<u8> {
        let Some(&b) = self.code.bytes.get(self.next) else {
            return bad("the code ends");
        };
        self.next += 1;
        Ok(b)
    }

    fn u16(&mut self) -> Run<u16> {
        Ok(u16::from_be_bytes([self.u8()?, self.u8()?]))
    }

    fn i32(&mut self) -> Run<i32> {
        let b = [self.u8()?, self.u8()?, self.u8()?, self.u8()?];
        Ok(i32::from_be_bytes(b))
    }

    fn push(&mut self, v: Value) -> Run<()> {
        if self.stack.len() >= self.code.max_stack {
            return bad("stack overflow");
        }
        self.stack.push(v);
        Ok(())
    }

    fn pop(&mut self) -> Run<Value> {
        self.stack.pop().map_or_else(|| bad("stack underflow"), Ok)
    }

    /// The last `n`, in the order they were pushed.
    fn pop_list(&mut self, n: usize) -> Run<Vec<Value>> {
        match self.stack.len().checked_sub(n) {
            Some(at) => Ok(self.stack.split_off(at)),
            None => bad("stack underflow"),
        }
    }

    fn load(&mut self, i: usize) -> Run<()> {
        match self.locals.get(i) {
            Some(&v) => self.push(v),
            None => bad("no such local"),
        }
    }

    fn store(&mut self, i: usize) -> Run<()> {
        let v = self.pop()?;
        match self.locals.get_mut(i) {
            Some(place) => *place = v,
            None => return bad("no such local"),
        }
        Ok(())
    }

    /// Jumps relative to the instruction.
    fn jump(&mut self, by: i32) -> Run<()> {
        match self.at.checked_add_signed(by as isize) {
            Some(to) if to < self.code.bytes.len() => self.next = to,
            _ => return bad("a jump out of the code"),
        }
        Ok(())
    }

    /// Whether to jump. Without knowing it goes one way a few times, then the other: loops end.
    fn decide(&mut self, known: bool, condition: bool) -> bool {
        if known {
            return condition;
        }
        let count = self.doubts.entry(self.at).or_default();
        *count += 1;
        condition == (*count <= MAX_DOUBTS)
    }

    fn jump_if(&mut self, condition: bool) -> Run<()> {
        let by = self.u16()? as i16;
        if condition {
            self.jump(by.into())?;
        }
        Ok(())
    }

    /// Puts copies of the last `n` places below the `under` places before them.
    fn duplicate(&mut self, n: usize, under: usize) -> Run<()> {
        // (a long or double is one entry here, but two places)
        let entries = |stack: &[Value], places: usize| -> Option<usize> {
            let (mut left, mut count) = (places, 0);
            while left > 0 {
                let v = stack.get(stack.len().checked_sub(count + 1)?)?;
                left = left.saturating_sub(if v.is_wide() { 2 } else { 1 });
                count += 1;
            }
            Some(count)
        };
        let Some(top) = entries(&self.stack, n) else {
            return bad("stack underflow");
        };
        let below = self.stack.len() - top;
        let Some(skip) = entries(&self.stack[..below], under) else {
            return bad("stack underflow");
        };
        if self.stack.len() + top > self.code.max_stack {
            return bad("stack overflow");
        }
        let copy = self.stack[below..].to_vec();
        self.stack.splice(below - skip..below - skip, copy);
        Ok(())
    }
}

/// Reads a class file by its name without `.class`.
pub type Source<'a> = Box<dyn FnMut(&str) -> Option<Vec<u8>> + 'a>;
/// A static field: name, type and value.
pub type Static = (Rc<str>, Rc<str>, Value);

pub struct Vm<'a> {
    source: Source<'a>,
    policy: Box<dyn Fn(&str) -> Policy + 'a>,
    ids: HashMap<Rc<str>, Option<ClassId>>,
    pub classes: Vec<Class>,
    pub objects: Vec<Object>,
    /// By owner and name; classes have no name.
    symbols: HashMap<(Rc<str>, Rc<str>), Ref>,
    /// By the method's name, and by its class.
    hooks: HashMap<Rc<str>, Hook>,
    class_hooks: HashMap<Rc<str>, Hook>,
    depth: usize,
    /// Superclasses that are being looked up.
    linking: usize,
    /// Steps left before a call is given up.
    pub steps: u64,
    /// Places for values left.
    pub room: usize,
    /// What the code asks an unknown object is answered as if nothing was going on: numbers are 0, and it
    /// is of every class.
    pub idle: bool,
    /// Methods that gave an unknown value, for whoever looks for what is missing.
    pub gaps: Option<HashMap<String, u32>>,
}

impl fmt::Debug for Vm<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vm")
            .field("classes", &self.classes.len())
            .field("objects", &self.objects.len())
            .field("steps", &self.steps)
            .field("room", &self.room)
            .finish_non_exhaustive()
    }
}

impl<'a> Vm<'a> {
    /// `steps` and `room` (values in memory) are what it may use altogether.
    pub fn new(
        source: Source<'a>,
        policy: impl Fn(&str) -> Policy + 'a,
        steps: u64,
        room: usize,
    ) -> Self {
        Vm {
            source,
            policy: Box::new(policy),
            ids: HashMap::new(),
            classes: Vec::new(),
            objects: Vec::new(),
            symbols: HashMap::new(),
            hooks: HashMap::new(),
            class_hooks: HashMap::new(),
            depth: 0,
            linking: 0,
            steps,
            room,
            idle: false,
            gaps: None,
        }
    }

    /// Sets the hook before all methods called `name`.
    pub fn hook(
        &mut self,
        name: &str,
        hook: impl Fn(&mut Vm<'_>, &Member, &[Value]) -> Run<Option<Value>> + 'static,
    ) {
        self.hooks.insert(name.into(), Rc::new(hook));
    }

    /// Sets the hook before all methods of `class`, as the code names it.
    pub fn hook_class(
        &mut self,
        class: &str,
        hook: impl Fn(&mut Vm<'_>, &Member, &[Value]) -> Run<Option<Value>> + 'static,
    ) {
        self.class_hooks.insert(class.into(), Rc::new(hook));
    }

    // ---- memory

    /// Pays for `n` more values.
    pub fn pay(&mut self, n: usize) -> Run<()> {
        self.room = match self.room.checked_sub(n) {
            Some(left) => left,
            None => return Err(FaultKind::Memory.into()),
        };
        Ok(())
    }

    /// Pays for the time a native method takes.
    pub fn work(&mut self, steps: usize) -> Run<()> {
        self.steps = match self.steps.checked_sub(steps as u64) {
            Some(left) => left,
            None => return Err(FaultKind::Steps.into()),
        };
        Ok(())
    }

    pub fn add(&mut self, object: Object) -> Run<Value> {
        // (an object without contents takes about four values' room)
        let contents = match &object {
            Object::Instance { fields: v, .. }
            | Object::Opaque { args: v, .. }
            | Object::Array(v)
            | Object::List(v)
            | Object::Set(v)
            | Object::Iterator(v, _) => v.len(),
            Object::Map(v) => 2 * v.len(),
            Object::Lambda(l) => 4 + l.bound.len(),
            Object::Text(t) => t.len() / 16,
            Object::Builder(t) => t.len() / 16,
            _ => 0,
        };
        self.pay(4 + contents)?;
        self.objects.push(object);
        Ok(Value::Ref(self.objects.len() - 1))
    }

    pub fn text(&mut self, text: &str) -> Run<Value> {
        self.add(Object::Text(text.into()))
    }

    /// The object a value points to.
    #[must_use]
    pub fn get(&self, v: Value) -> Option<&Object> {
        match v {
            Value::Ref(r) => self.objects.get(r),
            _ => None,
        }
    }

    #[must_use]
    pub fn str(&self, v: Value) -> Option<Rc<str>> {
        match self.get(v)? {
            Object::Text(t) => Some(Rc::clone(t)),
            _ => None,
        }
    }

    /// The name of an enum's constant.
    #[must_use]
    pub fn constant_name(&self, v: Value) -> Option<Rc<str>> {
        match self.get(v)? {
            Object::Instance { constant, .. } => constant.as_ref().map(|c| Rc::clone(&c.0)),
            _ => None,
        }
    }

    /// The elements of an array, list or set, the values of a map.
    #[must_use]
    pub fn elements(&self, v: Value) -> Option<Vec<Value>> {
        match self.get(v)? {
            Object::Array(l) | Object::List(l) | Object::Set(l) => Some(l.clone()),
            Object::Map(m) => Some(m.iter().map(|e| e.1).collect()),
            _ => None,
        }
    }

    // ---- classes

    /// The class of this name, when it is one that is run.
    pub fn class(&mut self, name: &str) -> Option<ClassId> {
        if let Some(id) = self.ids.get(name) {
            return *id;
        }
        let name: Rc<str> = name.into();
        // (what comes back here from its superclasses finds nothing: no circles)
        self.ids.insert(Rc::clone(&name), None);
        if self.linking >= MAX_ANCESTORS {
            return None;
        }
        self.linking += 1;
        let id = self.link(&name);
        self.linking -= 1;
        self.ids.insert(name, id);
        id
    }

    fn link(&mut self, name: &str) -> Option<ClassId> {
        let policy = (self.policy)(name);
        if matches!(policy, Policy::No | Policy::Never) {
            return None;
        }
        let bytes = (self.source)(name)?;
        if bytes.len() > MAX_CLASS || self.pay(bytes.len() / 8).is_err() {
            return None;
        }
        let file = match ClassFile::parse(&bytes) {
            Ok(file) if *file.name == *name => file,
            Ok(_) => return None,
            Err(e) => {
                log::debug!("[viewer] {name}.class: {}", e.0);
                return None;
            }
        };
        if policy == Policy::Enum && file.flags & ENUM == 0 {
            return None;
        }
        let mut superclass = None;
        if let Some(name) = &file.superclass {
            superclass = self.class(name);
            match (self.policy)(name) {
                Policy::Never => return None,
                Policy::Yes if superclass.is_none() => return None,
                _ => {}
            }
        }
        let mut size = superclass.map_or(0, |s| self.classes[s].size);
        let (mut places, mut statics) = (Vec::new(), Vec::new());
        for field in &file.fields {
            if field.flags & STATIC == 0 {
                places.push(size);
                size += 1;
            } else {
                places.push(statics.len());
                statics.push(zero(&field.desc));
            }
        }
        self.classes.push(Class {
            file,
            superclass,
            places,
            size,
            statics,
            started: false,
            calls: HashMap::new(),
            fields: HashMap::new(),
            loaded: HashMap::new(),
        });
        Some(self.classes.len() - 1)
    }

    #[must_use]
    pub fn class_name(&self, id: ClassId) -> &Rc<str> {
        &self.classes[id].file.name
    }

    /// The class and its superclasses, as far as they are run.
    pub fn ancestors(&self, id: ClassId) -> impl Iterator<Item = ClassId> + use<'_, 'a> {
        std::iter::successors(Some(id), |id| self.classes[*id].superclass)
    }

    /// Whether a class is, extends or implements another one.
    pub fn is_a(&mut self, id: ClassId, name: &str) -> bool {
        let mut open = vec![id];
        let mut seen = 0;
        while let Some(id) = open.pop() {
            let file = &self.classes[id].file;
            if *file.name == *name || file.superclass.as_deref() == Some(name) {
                return true;
            }
            let interfaces = file.interfaces.clone();
            open.extend(self.classes[id].superclass);
            for i in interfaces {
                if *i == *name {
                    return true;
                }
                open.extend(self.class(&i));
            }
            seen += 1;
            if seen > MAX_LOOKUP {
                break;
            }
        }
        self.steps = self.steps.saturating_sub(seen as u64);
        false
    }

    /// Runs the static initialiser, once. What fails in it is left as it is.
    pub fn start(&mut self, id: ClassId) -> Run<()> {
        if self.classes[id].started {
            return Ok(());
        }
        self.classes[id].started = true;
        if let Some(s) = self.classes[id].superclass {
            self.start(s)?;
        }
        for i in 0..self.classes[id].file.fields.len() {
            let field = &self.classes[id].file.fields[i];
            if field.flags & STATIC != 0 && field.constant != 0 {
                let v = self.constant(id, field.constant)?;
                let place = self.classes[id].places[i];
                self.classes[id].statics[place] = v;
            }
        }
        if let Some(m) = self.own_method(id, "<clinit>", "()V") {
            match self.run(id, m, Vec::new()) {
                Err(e) if matches!(e.kind, FaultKind::Thrown(_) | FaultKind::Bad(_)) => {
                    log::debug!("[viewer] {}: {e}", self.class_name(id));
                }
                r => {
                    r?;
                }
            }
        }
        Ok(())
    }

    fn own_method(&self, id: ClassId, name: &str, desc: &str) -> Option<usize> {
        let methods = &self.classes[id].file.methods;
        methods
            .iter()
            .position(|m| *m.name == *name && *m.desc == *desc)
    }

    /// The method with code an object of the class has: its own, a superclass's or an interface's.
    fn find_method(&mut self, id: ClassId, name: &str, desc: &str) -> Option<(ClassId, usize)> {
        let mut at = Some(id);
        let mut interfaces = Vec::new();
        while let Some(id) = at {
            if let Some(m) = self.own_method(id, name, desc)
                && self.classes[id].file.methods[m].code.is_some()
            {
                return Some((id, m));
            }
            interfaces.extend(self.classes[id].file.interfaces.iter().cloned());
            at = self.classes[id].superclass;
        }
        let mut seen = 0;
        while let Some(name_of) = interfaces.pop() {
            seen += 1;
            if seen > MAX_LOOKUP {
                break;
            }
            let Some(id) = self.class(&name_of) else {
                continue;
            };
            if let Some(m) = self.own_method(id, name, desc)
                && self.classes[id].file.methods[m].code.is_some()
            {
                return Some((id, m));
            }
            interfaces.extend(self.classes[id].file.interfaces.iter().cloned());
        }
        None
    }

    /// Methods of the class or its superclasses that `pick` takes, the class's own first.
    pub fn methods(&self, id: ClassId, pick: impl Fn(&str, &str, u16) -> bool) -> Vec<Member> {
        let mut found = Vec::new();
        for id in self.ancestors(id) {
            let file = &self.classes[id].file;
            for m in &file.methods {
                if m.code.is_some() && pick(&m.name, &m.desc, m.flags) {
                    found.push(Member {
                        owner: Rc::clone(&file.name),
                        name: Rc::clone(&m.name),
                        desc: Rc::clone(&m.desc),
                    });
                }
            }
        }
        found
    }

    // ---- fields

    /// The static field of a class, which is initialised first.
    pub fn static_field(&mut self, class: &str, name: &str) -> Run<Option<Value>> {
        let Some(id) = self.class(class) else {
            return Ok(None);
        };
        self.start(id)?;
        let class = &self.classes[id];
        let mut fields = class.file.fields.iter().zip(&class.places);
        let found = fields.find(|(f, _)| f.flags & STATIC != 0 && *f.name == *name);
        Ok(found.map(|(_, p)| class.statics[*p]))
    }

    /// The static fields of a class, which is initialised first.
    pub fn statics(&mut self, id: ClassId) -> Run<Vec<Static>> {
        self.start(id)?;
        Ok(self.started_statics(id))
    }

    /// The same as they are now.
    #[must_use]
    pub fn started_statics(&self, id: ClassId) -> Vec<Static> {
        let class = &self.classes[id];
        let fields = class.file.fields.iter().zip(&class.places);
        fields
            .filter(|(f, _)| f.flags & STATIC != 0)
            .map(|(f, p)| (Rc::clone(&f.name), Rc::clone(&f.desc), class.statics[*p]))
            .collect()
    }

    /// The fields of an object, those of its own class first: where they are declared, and their value.
    #[must_use]
    pub fn fields(&self, v: Value) -> Vec<(Member, Value)> {
        let Some(Object::Instance { class, fields, .. }) = self.get(v) else {
            return Vec::new();
        };
        let mut all = Vec::new();
        for id in self.ancestors(*class) {
            let class = &self.classes[id];
            for (f, place) in class.file.fields.iter().zip(&class.places) {
                if f.flags & STATIC == 0
                    && let Some(v) = fields.get(*place)
                {
                    let member = Member {
                        owner: Rc::clone(&class.file.name),
                        name: Rc::clone(&f.name),
                        desc: Rc::clone(&f.desc),
                    };
                    all.push((member, *v));
                }
            }
        }
        all
    }

    /// The field of an object by name, the one nearest to its class.
    #[must_use]
    pub fn field(&self, v: Value, name: &str) -> Option<Value> {
        self.place_of(v, None, name).map(|(_, v)| v)
    }

    /// The field of an object that `owner` declares.
    #[must_use]
    pub fn field_of(&self, v: Value, owner: &str, name: &str) -> Option<Value> {
        self.place_of(v, Some(owner), name).map(|(_, v)| v)
    }

    fn place_of(&self, v: Value, owner: Option<&str>, name: &str) -> Option<(usize, Value)> {
        let Object::Instance { class, fields, .. } = self.get(v)? else {
            return None;
        };
        for id in self.ancestors(*class) {
            let class = &self.classes[id];
            if owner.is_some_and(|o| *class.file.name != *o) {
                continue;
            }
            let mut places = class.file.fields.iter().zip(&class.places);
            let is_it = |f: &super::class::Field| f.flags & STATIC == 0 && *f.name == *name;
            if let Some((_, place)) = places.find(|(f, _)| is_it(f)) {
                return Some((*place, *fields.get(*place)?));
            }
        }
        None
    }

    /// Sets a field of an object; `false` when it has none of that name.
    pub fn set_field(&mut self, v: Value, name: &str, to: Value) -> bool {
        let place = self.place_of(v, None, name).map(|(place, _)| place);
        let Value::Ref(r) = v else { return false };
        match (place, self.objects.get_mut(r)) {
            (Some(place), Some(Object::Instance { fields, .. })) => {
                fields[place] = to;
                true
            }
            _ => false,
        }
    }

    // ---- calls

    /// Makes an object of a class, without its constructor.
    pub fn allocate(&mut self, class: &str) -> Run<Value> {
        let Some(id) = self.class(class) else {
            let class = class.into();
            let args = Vec::new();
            return self.add(Object::Opaque { class, args });
        };
        self.start(id)?;
        let mut fields = vec![Null; self.classes[id].size];
        for id in self.ancestors(id) {
            let class = &self.classes[id];
            for (f, place) in class.file.fields.iter().zip(&class.places) {
                if f.flags & STATIC == 0 {
                    fields[*place] = zero(&f.desc);
                }
            }
        }
        self.add(Object::Instance {
            class: id,
            fields,
            constant: None,
        })
    }

    /// Calls a static method.
    pub fn call_static(&mut self, m: &Member, args: Vec<Value>) -> Run<Value> {
        self.invoke(How::Static, m, args)
    }

    /// Calls a method of the object `args` starts with.
    pub fn call(&mut self, m: &Member, args: Vec<Value>) -> Run<Value> {
        self.invoke(How::Virtual, m, args)
    }

    /// Calls the constructor `desc` on a new object.
    pub fn construct(&mut self, class: &str, desc: &str, args: &[Value]) -> Run<Value> {
        let object = self.allocate(class)?;
        self.initialise(object, class, desc, args)?;
        Ok(object)
    }

    /// Calls the constructor `desc` of a class on an object.
    pub fn initialise(
        &mut self,
        object: Value,
        class: &str,
        desc: &str,
        args: &[Value],
    ) -> Run<Value> {
        let m = Member {
            owner: class.into(),
            name: "<init>".into(),
            desc: desc.into(),
        };
        self.invoke(How::Special, &m, [&[object], args].concat())
    }

    fn invoke(&mut self, how: How, m: &Member, args: Vec<Value>) -> Run<Value> {
        let hooks = [self.hooks.get(&m.name), self.class_hooks.get(&m.owner)];
        for hook in hooks.map(|h| h.map(Rc::clone)).into_iter().flatten() {
            if let Some(v) = hook(self, m, &args)? {
                return Ok(v);
            }
        }
        let class = match (how, args.first()) {
            (How::Virtual, Some(&receiver)) => match self.get(receiver) {
                Some(Object::Instance { class, .. }) => Some(*class),
                Some(Object::Lambda(l)) => {
                    let l = Rc::clone(l);
                    // a default method of the interface, or else its only one without code
                    let own = self.class(&m.owner);
                    match own.and_then(|c| self.find_method(c, &m.name, &m.desc)) {
                        Some((class, method)) => return self.run(class, method, args),
                        None if natives::of_function(&m.name) => None,
                        None => return self.call_lambda(&l, &args[1..]),
                    }
                }
                _ => None,
            },
            _ => self.class(&m.owner),
        };
        if let Some((class, method)) = class.and_then(|c| self.find_method(c, &m.name, &m.desc)) {
            return self.run(class, method, args);
        }
        self.work(4)?;
        let v = natives::call(self, m, &args)?;
        if v.is_unknown()
            && let Some(gaps) = &mut self.gaps
        {
            *gaps.entry(format!("{}.{}", m.owner, m.name)).or_default() += 1;
        }
        let asked = args.first().filter(|_| how == How::Virtual);
        match asked {
            Some(asked) if v.is_unknown() => Ok(self.answer(*asked, signature(&m.desc).1)),
            _ => Ok(v),
        }
    }

    /// Calls a function object: a lambda, or an object with one method that fits.
    pub fn apply(&mut self, f: Value, args: &[Value]) -> Run<Value> {
        match self.get(f) {
            Some(Object::Lambda(l)) => {
                let l = Rc::clone(l);
                self.call_lambda(&l, args)
            }
            Some(Object::Instance { class, .. }) => {
                let class = *class;
                let methods = &self.classes[class].file.methods;
                let fits = |m: &&super::class::Method| {
                    m.flags & STATIC == 0
                        && !m.name.starts_with('<')
                        && signature(&m.desc).0.len() == args.len()
                };
                let Some(m) = methods.iter().position(|m| fits(&m)) else {
                    return Ok(Unknown);
                };
                self.run(class, m, [&[f], args].concat())
            }
            _ => Ok(Unknown),
        }
    }

    fn call_lambda(&mut self, l: &Lambda, args: &[Value]) -> Run<Value> {
        // (one may call the next without a method of a class that is run in between)
        if self.depth >= MAX_DEPTH {
            return Err(FaultKind::Depth.into());
        }
        let args = [&l.bound, args].concat();
        self.depth += 1;
        let result = match l.kind {
            5 | 9 => self.invoke(How::Virtual, &l.target, args),
            6 => self.invoke(How::Static, &l.target, args),
            7 => self.invoke(How::Special, &l.target, args),
            8 => self.construct(&l.target.owner, &l.target.desc, &args),
            _ => natives::call_own(self, l, &args[l.bound.len()..]),
        };
        self.depth -= 1;
        result
    }

    fn run(&mut self, class: ClassId, method: usize, args: Vec<Value>) -> Run<Value> {
        if self.depth >= MAX_DEPTH {
            return Err(FaultKind::Depth.into());
        }
        let m = self.classes[class].file.methods[method].clone();
        let (params, returns) = signature(&m.desc);
        let Some(code) = m.code else {
            return Ok(unknown(returns));
        };
        let this = usize::from(m.flags & STATIC == 0);
        if args.len() != this + params.len() {
            return bad("wrong number of arguments");
        }
        // (paid back in the end)
        let room = code.max_stack + code.max_locals;
        self.pay(room)?;
        self.work(room / 8)?;
        let mut locals = Vec::with_capacity(code.max_locals);
        for (i, v) in args.into_iter().enumerate() {
            locals.push(v);
            let desc = i.checked_sub(this).and_then(|i| params.get(i));
            if matches!(desc, Some(&("J" | "D"))) {
                locals.push(Null);
            }
        }
        if locals.len() > code.max_locals {
            return bad("no such local");
        }
        locals.resize(code.max_locals, Null);
        let mut frame = Frame {
            class,
            code,
            at: 0,
            next: 0,
            stack: Vec::new(),
            locals,
            doubts: HashMap::new(),
        };
        self.depth += 1;
        let result = loop {
            match self.step(&mut frame) {
                Ok(None) => {}
                Ok(Some(v)) => break Ok(v),
                Err(mut e) => {
                    if e.at.is_empty() {
                        let file = &self.classes[class].file;
                        e.at = format!("{}.{}", file.name, file.methods[method].name);
                    }
                    break Err(e);
                }
            }
        };
        self.depth -= 1;
        self.room += room;
        result
    }

    // ---- instructions

    fn constant(&mut self, class: ClassId, i: u16) -> Run<Value> {
        let file = &self.classes[class].file;
        match file.constant(i) {
            Const::Int(v) => return Ok(Int(*v)),
            Const::Float(v) => return Ok(Float(*v)),
            Const::Long(v) => return Ok(Long(*v)),
            Const::Double(v) => return Ok(Double(*v)),
            _ => {}
        }
        if let Some(v) = self.classes[class].loaded.get(&i) {
            return Ok(*v);
        }
        let v = match file.constant(i) {
            Const::String(t) => match file.text(*t).cloned() {
                Some(t) => self.add(Object::Text(t))?,
                None => return bad("no such constant"),
            },
            Const::Class(_) => match file.class_name(i) {
                Some(name) => self.symbol(name, None)?,
                None => return bad("no such constant"),
            },
            _ => Unknown,
        };
        self.classes[class].loaded.insert(i, v);
        Ok(v)
    }

    /// The one object for a class, or for a static field of a class that is not run.
    pub fn symbol(&mut self, owner: Rc<str>, name: Option<Rc<str>>) -> Run<Value> {
        let key = (Rc::clone(&owner), name.clone().unwrap_or_default());
        if let Some(&r) = self.symbols.get(&key) {
            return Ok(Value::Ref(r));
        }
        let v = self.add(match name {
            Some(name) => Object::Symbol { owner, name },
            None => Object::Class(owner),
        })?;
        if let Value::Ref(r) = v {
            self.symbols.insert(key, r);
        }
        Ok(v)
    }

    fn call_at(&mut self, class: ClassId, i: u16) -> Run<Rc<Call>> {
        if let Some(call) = self.classes[class].calls.get(&i) {
            return Ok(Rc::clone(call));
        }
        let Some(member) = self.classes[class].file.member(i) else {
            return bad("no such method");
        };
        let params = signature(&member.desc).0.len();
        let call = Rc::new(Call { member, params });
        self.classes[class].calls.insert(i, Rc::clone(&call));
        Ok(call)
    }

    fn access_at(&mut self, class: ClassId, i: u16, is_static: bool) -> Run<Rc<Access>> {
        if let Some(access) = self.classes[class].fields.get(&(i, is_static)) {
            return Ok(Rc::clone(access));
        }
        let Some(member) = self.classes[class].file.member(i) else {
            return bad("no such field");
        };
        let mut open: Vec<ClassId> = self.class(&member.owner).into_iter().collect();
        let (mut found, mut seen) = (None, 0);
        while let Some(id) = open.pop() {
            let c = &self.classes[id];
            let is_it = |f: &super::class::Field| {
                (f.flags & STATIC != 0) == is_static
                    && f.name == member.name
                    && f.desc == member.desc
            };
            if let Some(f) = c.file.fields.iter().position(is_it) {
                found = Some((id, c.places[f]));
                break;
            }
            let interfaces = c.file.interfaces.clone();
            let superclass = c.superclass;
            seen += 1;
            if is_static && seen < MAX_LOOKUP {
                open.extend(interfaces.iter().filter_map(|i| self.class(i)));
            }
            open.extend(superclass);
        }
        let access = Rc::new(Access { member, found });
        let fields = &mut self.classes[class].fields;
        fields.insert((i, is_static), Rc::clone(&access));
        Ok(access)
    }

    fn get_static(&mut self, access: &Access) -> Run<Value> {
        if let Some((class, place)) = access.found {
            self.start(class)?;
            return Ok(self.classes[class].statics[place]);
        }
        let Member { owner, name, desc } = &access.member;
        if !desc.starts_with(['L', '[']) {
            return Ok(unknown(desc));
        }
        self.symbol(Rc::clone(owner), Some(Rc::clone(name)))
    }

    fn get_field(&mut self, object: Value, access: &Access) -> Value {
        match (self.get(object), access.found) {
            (Some(Object::Instance { fields, .. }), Some((_, place))) => {
                fields.get(place).copied().unwrap_or(Unknown)
            }
            (Some(Object::Opaque { args, .. }), _) => {
                // (Vector3f has public fields)
                let axis = ["x", "y", "z"]
                    .iter()
                    .position(|a| **a == *access.member.name);
                let v = axis.filter(|_| args.len() == 3).map(|i| args[i]);
                v.unwrap_or_else(|| unknown(&access.member.desc))
            }
            _ => self.answer(object, &access.member.desc),
        }
    }

    /// What an object that is not known says of itself, see [`Vm::idle`].
    fn answer(&self, asked: Value, desc: &str) -> Value {
        let number = !desc.starts_with(['L', '[', 'V']);
        if self.idle && asked.is_unknown() && number {
            zero(desc)
        } else {
            unknown(desc)
        }
    }

    fn dynamic(&mut self, f: &mut Frame, i: u16) -> Run<()> {
        let file = &self.classes[f.class].file;
        let Const::Dynamic(bootstrap, name_type) = *file.constant(i) else {
            return bad("no such call site");
        };
        let handle = |i: u16| match file.constant(i) {
            Const::Handle(kind, member) => file.member(*member).map(|m| (*kind, m)),
            _ => None,
        };
        let entry = file.bootstraps.get(usize::from(bootstrap)).cloned();
        let method = entry.as_ref().and_then(|b| handle(b.handle));
        let (Some(entry), Some((_, method)), Some((name, desc))) =
            (entry, method, file.name_type(name_type))
        else {
            return bad("no such call site");
        };
        let (params, returns) = signature(&desc);
        let implementation = entry.args.get(1).and_then(|i| handle(*i));
        let args = f.pop_list(params.len())?;
        let v = match (&*method.name, implementation) {
            ("metafactory" | "altMetafactory", Some((kind, target))) => {
                let bound = args;
                self.add(Object::Lambda(Rc::new(Lambda {
                    kind,
                    target,
                    bound,
                })))?
            }
            ("makeConcatWithConstants", _) => {
                let first = entry.args.first().copied().unwrap_or(0);
                let recipe = self.constant(f.class, first)?;
                let recipe = self.str(recipe).unwrap_or_default();
                let mut constants = entry.args.iter().skip(1);
                let mut args = args.iter().zip(&params);
                let mut text = String::new();
                let mut known = true;
                for c in recipe.chars() {
                    let (v, desc) = match c {
                        '\u{1}' => args.next().map_or((Unknown, ""), |(v, d)| (*v, *d)),
                        '\u{2}' => match constants.next() {
                            Some(i) => (self.constant(f.class, *i)?, ""),
                            None => (Unknown, ""),
                        },
                        c => {
                            text.push(c);
                            continue;
                        }
                    };
                    match natives::to_text(self, v, desc) {
                        Some(t) => text += &t,
                        None => known = false,
                    }
                }
                if known { self.text(&text)? } else { Unknown }
            }
            ("bootstrap", _) if *name == *"equals" && args.len() == 2 => {
                Int(natives::equal(self, args[0], args[1])?.into())
            }
            ("typeSwitch" | "enumSwitch", _) => self.type_switch(f.class, &entry.args, &args)?,
            _ => unknown(returns),
        };
        f.push(v)
    }

    /// The index of the first case from `args[1]` on that fits `args[0]`.
    fn type_switch(&mut self, class: ClassId, labels: &[u16], args: &[Value]) -> Run<Value> {
        let &[v, Int(from)] = args else {
            return Ok(Unknown);
        };
        if v == Null {
            return Ok(Int(-1));
        }
        for (i, label) in labels.iter().enumerate().skip(from.max(0) as usize) {
            let label = self.constant(class, *label)?;
            let fits = match self.get(label) {
                Some(Object::Class(name)) => {
                    let name = Rc::clone(name);
                    self.instance_of(v, &name)
                }
                Some(Object::Text(name)) => match self.get(v) {
                    Some(Object::Instance { constant, .. }) => {
                        constant.as_ref().is_some_and(|c| c.0 == *name)
                    }
                    Some(Object::Text(t)) => t == name,
                    _ => false,
                },
                _ => label == v,
            };
            if fits {
                return Ok(Int(i as i32));
            }
        }
        Ok(Int(labels.len() as i32))
    }

    fn instance_of(&mut self, v: Value, class: &str) -> bool {
        match self.get(v) {
            Some(Object::Instance { class: id, .. }) => {
                let id = *id;
                class == "java/lang/Object" || self.is_a(id, class)
            }
            Some(object) => natives::is_a(object, class),
            None => false,
        }
    }

    fn array(&mut self, dims: &[Value], desc: &str) -> Run<Value> {
        let Some((first, rest)) = dims.split_first() else {
            return Ok(Null);
        };
        let Int(len) = *first else {
            return Ok(Unknown);
        };
        let Ok(len) = usize::try_from(len) else {
            return Err(FaultKind::Thrown("NegativeArraySizeException".into()).into());
        };
        let inner = desc.strip_prefix('[').unwrap_or(desc);
        if rest.is_empty() {
            if len > self.room {
                return Err(FaultKind::Memory.into());
            }
            return self.add(Object::Array(vec![zero(inner); len]));
        }
        let mut list = Vec::new();
        for _ in 0..len {
            self.work(1)?;
            list.push(self.array(rest, inner)?);
        }
        self.add(Object::Array(list))
    }

    /// Runs one instruction; gives the result of a return.
    #[allow(clippy::too_many_lines)] // (one arm per group of instructions)
    fn step(&mut self, f: &mut Frame) -> Run<Option<Value>> {
        self.steps = match self.steps.checked_sub(1) {
            Some(left) => left,
            None => return Err(FaultKind::Steps.into()),
        };
        f.at = f.next;
        let op = f.u8()?;
        // two values of a kind to one
        macro_rules! binary {
            ($kind:ident, $unknown:expr, |$a:ident, $b:ident| $e:expr) => {{
                let (b, a) = (f.pop()?, f.pop()?);
                f.push(match (a, b) {
                    (Value::$kind($a), Value::$kind($b)) => $e,
                    _ => $unknown,
                })?;
            }};
        }
        macro_rules! unary {
            ($kind:ident, $unknown:expr, |$a:ident| $e:expr) => {{
                let v = match f.pop()? {
                    Value::$kind($a) => $e,
                    _ => $unknown,
                };
                f.push(v)?;
            }};
        }
        match op {
            0x00 => {}
            0x01 => f.push(Null)?,
            0x02..=0x08 => f.push(Int(i32::from(op) - 3))?,
            0x09..=0x0a => f.push(Long(i64::from(op) - 9))?,
            0x0b..=0x0d => f.push(Float(f32::from(op) - 11.0))?,
            0x0e..=0x0f => f.push(Double(f64::from(op) - 14.0))?,
            0x10 => {
                let v = f.u8()? as i8;
                f.push(Int(v.into()))?;
            }
            0x11 => {
                let v = f.u16()? as i16;
                f.push(Int(v.into()))?;
            }
            0x12 => {
                let i = f.u8()?.into();
                let v = self.constant(f.class, i)?;
                f.push(v)?;
            }
            0x13 | 0x14 => {
                let i = f.u16()?;
                let v = self.constant(f.class, i)?;
                f.push(v)?;
            }
            0x15..=0x19 => {
                let i = f.u8()?.into();
                f.load(i)?;
            }
            0x1a..=0x2d => f.load(usize::from(op - 0x1a) % 4)?,
            0x2e..=0x35 => {
                let (i, array) = (f.pop()?, f.pop()?);
                let wide = matches!(op, 0x2f | 0x31);
                let v = match (self.get(array), i) {
                    (Some(Object::Array(l)), Int(i)) => {
                        usize::try_from(i).ok().and_then(|i| l.get(i)).copied()
                    }
                    _ => None,
                };
                f.push(v.unwrap_or(if wide { UnknownWide } else { Unknown }))?;
            }
            0x36..=0x3a => {
                let i = f.u8()?.into();
                f.store(i)?;
            }
            0x3b..=0x4e => f.store(usize::from(op - 0x3b) % 4)?,
            0x4f..=0x56 => {
                let (v, i, array) = (f.pop()?, f.pop()?, f.pop()?);
                if let (Value::Ref(r), Int(i)) = (array, i)
                    && let Some(Object::Array(l)) = self.objects.get_mut(r)
                    && let Some(place) = usize::try_from(i).ok().and_then(|i| l.get_mut(i))
                {
                    *place = v;
                }
            }
            0x57 => {
                f.pop()?;
            }
            0x58 => {
                if !f.pop()?.is_wide() {
                    f.pop()?;
                }
            }
            0x59..=0x5b => f.duplicate(1, usize::from(op - 0x59))?,
            0x5c..=0x5e => f.duplicate(2, usize::from(op - 0x5c))?,
            0x5f => {
                let (b, a) = (f.pop()?, f.pop()?);
                f.push(b)?;
                f.push(a)?;
            }
            0x60 => binary!(Int, Unknown, |a, b| Int(a.wrapping_add(b))),
            0x61 => binary!(Long, UnknownWide, |a, b| Long(a.wrapping_add(b))),
            0x62 => binary!(Float, Unknown, |a, b| Float(a + b)),
            0x63 => binary!(Double, UnknownWide, |a, b| Double(a + b)),
            0x64 => binary!(Int, Unknown, |a, b| Int(a.wrapping_sub(b))),
            0x65 => binary!(Long, UnknownWide, |a, b| Long(a.wrapping_sub(b))),
            0x66 => binary!(Float, Unknown, |a, b| Float(a - b)),
            0x67 => binary!(Double, UnknownWide, |a, b| Double(a - b)),
            0x68 => binary!(Int, Unknown, |a, b| Int(a.wrapping_mul(b))),
            0x69 => binary!(Long, UnknownWide, |a, b| Long(a.wrapping_mul(b))),
            0x6a => binary!(Float, Unknown, |a, b| Float(a * b)),
            0x6b => binary!(Double, UnknownWide, |a, b| Double(a * b)),
            0x6c => binary!(Int, Unknown, |a, b| match b {
                0 => Unknown,
                b => Int(a.wrapping_div(b)),
            }),
            0x6d => binary!(Long, UnknownWide, |a, b| match b {
                0 => UnknownWide,
                b => Long(a.wrapping_div(b)),
            }),
            0x6e => binary!(Float, Unknown, |a, b| Float(a / b)),
            0x6f => binary!(Double, UnknownWide, |a, b| Double(a / b)),
            0x70 => binary!(Int, Unknown, |a, b| match b {
                0 => Unknown,
                b => Int(a.wrapping_rem(b)),
            }),
            0x71 => binary!(Long, UnknownWide, |a, b| match b {
                0 => UnknownWide,
                b => Long(a.wrapping_rem(b)),
            }),
            0x72 => binary!(Float, Unknown, |a, b| Float(a % b)),
            0x73 => binary!(Double, UnknownWide, |a, b| Double(a % b)),
            0x74 => unary!(Int, Unknown, |a| Int(a.wrapping_neg())),
            0x75 => unary!(Long, UnknownWide, |a| Long(a.wrapping_neg())),
            0x76 => unary!(Float, Unknown, |a| Float(-a)),
            0x77 => unary!(Double, UnknownWide, |a| Double(-a)),
            0x78 => binary!(Int, Unknown, |a, b| Int(a.wrapping_shl(b as u32))),
            0x7a => binary!(Int, Unknown, |a, b| Int(a.wrapping_shr(b as u32))),
            0x7c => binary!(Int, Unknown, |a, b| Int(
                (a as u32).wrapping_shr(b as u32) as i32
            )),
            0x79 | 0x7b | 0x7d => {
                let (by, v) = (f.pop()?, f.pop()?);
                f.push(match (v, by) {
                    (Long(v), Int(by)) if op == 0x79 => Long(v.wrapping_shl(by as u32)),
                    (Long(v), Int(by)) if op == 0x7b => Long(v.wrapping_shr(by as u32)),
                    (Long(v), Int(by)) => Long((v as u64).wrapping_shr(by as u32) as i64),
                    _ => UnknownWide,
                })?;
            }
            0x7e => binary!(Int, Unknown, |a, b| Int(a & b)),
            0x7f => binary!(Long, UnknownWide, |a, b| Long(a & b)),
            0x80 => binary!(Int, Unknown, |a, b| Int(a | b)),
            0x81 => binary!(Long, UnknownWide, |a, b| Long(a | b)),
            0x82 => binary!(Int, Unknown, |a, b| Int(a ^ b)),
            0x83 => binary!(Long, UnknownWide, |a, b| Long(a ^ b)),
            0x84 => {
                let (i, by) = (f.u8()?.into(), f.u8()? as i8);
                Self::increment(f, i, by.into())?;
            }
            0x85 => unary!(Int, UnknownWide, |a| Long(a.into())),
            0x86 => unary!(Int, Unknown, |a| Float(a as f32)),
            0x87 => unary!(Int, UnknownWide, |a| Double(a.into())),
            0x88 => unary!(Long, Unknown, |a| Int(a as i32)),
            0x89 => unary!(Long, Unknown, |a| Float(a as f32)),
            0x8a => unary!(Long, UnknownWide, |a| Double(a as f64)),
            0x8b => unary!(Float, Unknown, |a| Int(a as i32)),
            0x8c => unary!(Float, UnknownWide, |a| Long(a as i64)),
            0x8d => unary!(Float, UnknownWide, |a| Double(a.into())),
            0x8e => unary!(Double, Unknown, |a| Int(a as i32)),
            0x8f => unary!(Double, UnknownWide, |a| Long(a as i64)),
            0x90 => unary!(Double, Unknown, |a| Float(a as f32)),
            0x91 => unary!(Int, Unknown, |a| Int((a as i8).into())),
            0x92 => unary!(Int, Unknown, |a| Int((a as u16).into())),
            0x93 => unary!(Int, Unknown, |a| Int((a as i16).into())),
            0x94 => binary!(Long, Unknown, |a, b| Int(a.cmp(&b) as i32)),
            0x95 | 0x96 => binary!(Float, Unknown, |a, b| compare(
                a.partial_cmp(&b),
                op == 0x96
            )),
            0x97 | 0x98 => binary!(Double, Unknown, |a, b| compare(
                a.partial_cmp(&b),
                op == 0x98
            )),
            0x99..=0x9e => {
                let v = f.pop()?.int();
                let jumps = f.decide(v.is_some(), holds(op - 0x99, v.unwrap_or(0), 0));
                f.jump_if(jumps)?;
            }
            0x9f..=0xa4 => {
                let (b, a) = (f.pop()?.int(), f.pop()?.int());
                let jumps = holds(op - 0x9f, a.unwrap_or(0), b.unwrap_or(0));
                let jumps = f.decide(a.is_some() && b.is_some(), jumps);
                f.jump_if(jumps)?;
            }
            0xa5 | 0xa6 => {
                let (b, a) = (f.pop()?, f.pop()?);
                f.jump_if((a == b && !a.is_unknown()) == (op == 0xa5))?;
            }
            0xa7 => f.jump_if(true)?,
            0xaa | 0xab => {
                f.next = f.at / 4 * 4 + 4;
                let other = f.i32()?;
                let v = f.pop()?.int().unwrap_or(0);
                let mut by = other;
                if op == 0xaa {
                    let (low, high) = (f.i32()?, f.i32()?);
                    if (low..=high).contains(&v) {
                        // (the distance fits: both ends are 32 bit)
                        let skip = (i64::from(v) - i64::from(low)) as usize;
                        f.next = f.next.saturating_add(skip.saturating_mul(4));
                        by = f.i32()?;
                    }
                } else {
                    for _ in 0..f.i32()? {
                        self.work(1)?;
                        let (key, to) = (f.i32()?, f.i32()?);
                        if key == v {
                            by = to;
                            break;
                        }
                    }
                }
                f.jump(by)?;
            }
            0xac..=0xb0 => return f.pop().map(Some),
            0xb1 => return Ok(Some(Null)),
            0xb2 => {
                let i = f.u16()?;
                let access = self.access_at(f.class, i, true)?;
                let v = self.get_static(&access)?;
                f.push(v)?;
            }
            0xb3 => {
                let (i, v) = (f.u16()?, f.pop()?);
                if let Some((class, place)) = self.access_at(f.class, i, true)?.found {
                    self.start(class)?;
                    self.classes[class].statics[place] = v;
                }
            }
            0xb4 => {
                let (i, object) = (f.u16()?, f.pop()?);
                let access = self.access_at(f.class, i, false)?;
                let v = self.get_field(object, &access);
                f.push(v)?;
            }
            0xb5 => {
                let i = f.u16()?;
                let (v, object) = (f.pop()?, f.pop()?);
                let access = self.access_at(f.class, i, false)?;
                if let (Value::Ref(r), Some((_, place))) = (object, access.found)
                    && let Some(Object::Instance { fields, .. }) = self.objects.get_mut(r)
                    && let Some(field) = fields.get_mut(place)
                {
                    *field = v;
                }
            }
            0xb6..=0xb9 => {
                let i = f.u16()?;
                if op == 0xb9 {
                    f.u16()?;
                }
                let call = self.call_at(f.class, i)?;
                let args = f.pop_list(call.params + usize::from(op != 0xb8))?;
                let how = match op {
                    0xb8 => How::Static,
                    0xb7 => How::Special,
                    _ => How::Virtual,
                };
                let v = self.invoke(how, &call.member, args)?;
                if !call.member.desc.ends_with(")V") {
                    f.push(v)?;
                }
            }
            0xba => {
                let i = f.u16()?;
                f.u16()?;
                self.dynamic(f, i)?;
            }
            0xbb => {
                let i = f.u16()?;
                let Some(name) = self.classes[f.class].file.class_name(i) else {
                    return bad("no such class");
                };
                let v = self.allocate(&name)?;
                f.push(v)?;
            }
            0xbc => {
                let desc = match f.u8()? {
                    6 => "F",
                    7 => "D",
                    11 => "J",
                    _ => "I",
                };
                let len = f.pop()?;
                let v = self.array(&[len], desc)?;
                f.push(v)?;
            }
            0xbd => {
                f.u16()?;
                let len = f.pop()?;
                let v = self.array(&[len], "L")?;
                f.push(v)?;
            }
            0xbe => {
                let array = f.pop()?;
                f.push(match self.get(array) {
                    Some(Object::Array(l)) => Int(l.len() as i32),
                    _ => Unknown,
                })?;
            }
            0xbf => {
                let e = f.pop()?;
                let what = match self.get(e) {
                    Some(Object::Opaque { class, .. }) => class.to_string(),
                    Some(Object::Instance { class, .. }) => self.class_name(*class).to_string(),
                    _ => "an exception".to_string(),
                };
                return Err(FaultKind::Thrown(what).into());
            }
            0xc0 => {
                f.u16()?;
            }
            0xc1 => {
                let (i, v) = (f.u16()?, f.pop()?);
                let Some(name) = self.classes[f.class].file.class_name(i) else {
                    return bad("no such class");
                };
                let is = self.instance_of(v, &name) || self.idle && v.is_unknown();
                f.push(if v.is_unknown() && !self.idle {
                    Unknown
                } else {
                    Int(is.into())
                })?;
            }
            0xc2 | 0xc3 => {
                f.pop()?;
            }
            0xc4 => {
                let op = f.u8()?;
                let i = f.u16()?.into();
                match op {
                    0x15..=0x19 => f.load(i)?,
                    0x36..=0x3a => f.store(i)?,
                    0x84 => {
                        let by = f.u16()? as i16;
                        Self::increment(f, i, by.into())?;
                    }
                    _ => return bad("unknown instruction"),
                }
            }
            0xc5 => {
                let (i, dims) = (f.u16()?, f.u8()?);
                let dims = f.pop_list(dims.into())?;
                let name = self.classes[f.class].file.class_name(i);
                let v = self.array(&dims, name.as_deref().unwrap_or("[L"))?;
                f.push(v)?;
            }
            0xc6 | 0xc7 => {
                let is_null = f.pop()? == Null;
                f.jump_if(is_null == (op == 0xc6))?;
            }
            0xc8 => {
                let by = f.i32()?;
                f.jump(by)?;
            }
            _ => return bad("unknown instruction"),
        }
        Ok(None)
    }

    fn increment(f: &mut Frame, i: usize, by: i32) -> Run<()> {
        match f.locals.get_mut(i) {
            Some(Int(v)) => *v = v.wrapping_add(by),
            Some(_) => {}
            None => return bad("no such local"),
        }
        Ok(())
    }
}

/// `nan` is what the instruction gives when one of the two is not a number.
fn compare(order: Option<std::cmp::Ordering>, nan: bool) -> Value {
    Int(order.map_or(if nan { 1 } else { -1 }, |o| o as i32))
}

/// The conditions in the order of the instructions: ==, !=, <, >=, >, <=.
fn holds(which: u8, a: i32, b: i32) -> bool {
    match which {
        0 => a == b,
        1 => a != b,
        2 => a < b,
        3 => a >= b,
        4 => a > b,
        _ => a <= b,
    }
}
