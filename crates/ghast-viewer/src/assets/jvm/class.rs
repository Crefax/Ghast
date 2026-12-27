//! Class files, as far as [`super::run`] needs them. The jar is not to be trusted: whatever is in the
//! bytes, reading them gives a class or an error, and never takes more memory than a few times their size.

use std::rc::Rc;

/// Flags of classes, fields and methods.
pub const STATIC: u16 = 0x0008;
pub const ENUM: u16 = 0x4000;

/// What a class file that cannot be read has wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Malformed(pub &'static str);

type Result<T> = std::result::Result<T, Malformed>;

#[derive(Debug, Clone, PartialEq)]
pub enum Const {
    /// Index 0, the index after a long or double, and kinds the interpreter has no use for.
    Nothing,
    Text(Rc<str>),
    Int(i32),
    Float(f32),
    Long(i64),
    Double(f64),
    Class(u16),
    String(u16),
    /// A field, method or interface method: class, name and type.
    Member(u16, u16),
    NameType(u16, u16),
    /// Kind of reference, member.
    Handle(u8, u16),
    /// Entry of the bootstrap table, name and type.
    Dynamic(u16, u16),
}

/// A member as the code names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Member {
    pub owner: Rc<str>,
    pub name: Rc<str>,
    pub desc: Rc<str>,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub flags: u16,
    pub name: Rc<str>,
    pub desc: Rc<str>,
    /// Constant pool index of its value, 0 without one.
    pub constant: u16,
}

#[derive(Debug)]
pub struct Code {
    pub max_stack: usize,
    pub max_locals: usize,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Method {
    pub flags: u16,
    pub name: Rc<str>,
    pub desc: Rc<str>,
    pub code: Option<Rc<Code>>,
}

/// The method handle and the arguments of a bootstrap method.
#[derive(Debug, Clone)]
pub struct Bootstrap {
    pub handle: u16,
    pub args: Vec<u16>,
}

#[derive(Debug)]
pub struct ClassFile {
    pub flags: u16,
    pub name: Rc<str>,
    pub superclass: Option<Rc<str>>,
    pub interfaces: Vec<Rc<str>>,
    pub fields: Vec<Field>,
    pub methods: Vec<Method>,
    pub bootstraps: Vec<Bootstrap>,
    consts: Vec<Const>,
}

struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (head, rest) = self
            .rest
            .split_at_checked(n)
            .ok_or(Malformed("cut short"))?;
        self.rest = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (head, rest) = self
            .rest
            .split_first_chunk()
            .ok_or(Malformed("cut short"))?;
        self.rest = rest;
        Ok(*head)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        self.array().map(u16::from_be_bytes)
    }

    fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_be_bytes)
    }

    /// A list with its length before it.
    fn list<T>(&mut self, mut one: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        // (grows as it is read: the length may be a lie)
        (0..self.u16()?).map(|_| one(self)).collect()
    }
}

impl ClassFile {
    pub fn parse(bytes: &[u8]) -> Result<ClassFile> {
        let mut r = Reader { rest: bytes };
        if r.u32()? != 0xCAFE_BABE {
            return Err(Malformed("not a class file"));
        }
        r.u32()?; // version
        let mut class = ClassFile {
            flags: 0,
            name: "".into(),
            superclass: None,
            interfaces: Vec::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            bootstraps: Vec::new(),
            consts: constants(&mut r)?,
        };
        class.flags = r.u16()?;
        class.name = class.class_name(r.u16()?).ok_or(Malformed("no name"))?;
        let superclass = r.u16()?;
        class.superclass = class.class_name(superclass);
        let interfaces = r.list(Reader::u16)?;
        let named = interfaces.iter().filter_map(|&i| class.class_name(i));
        class.interfaces = named.collect();
        class.fields = r.list(|r| class.field(r))?;
        class.methods = r.list(|r| class.method(r))?;
        let mut bootstraps = Vec::new();
        class.attributes(&mut r, |name, mut body| {
            if name == "BootstrapMethods" {
                bootstraps = body.list(|r| {
                    let handle = r.u16()?;
                    let args = r.list(Reader::u16)?;
                    Ok(Bootstrap { handle, args })
                })?;
            }
            Ok(())
        })?;
        class.bootstraps = bootstraps;
        Ok(class)
    }

    fn attributes(
        &self,
        r: &mut Reader<'_>,
        mut each: impl FnMut(&str, Reader<'_>) -> Result<()>,
    ) -> Result<()> {
        for _ in 0..r.u16()? {
            let name = r.u16()?;
            let len = r.u32()?;
            let rest = r.take(len as usize)?;
            each(self.text(name).map_or("", |t| t), Reader { rest })?;
        }
        Ok(())
    }

    fn name_and_type(&self, r: &mut Reader<'_>) -> Result<(Rc<str>, Rc<str>)> {
        let (name, desc) = (r.u16()?, r.u16()?);
        let both = self.text(name).zip(self.text(desc));
        let (name, desc) = both.ok_or(Malformed("a member without a name"))?;
        Ok((Rc::clone(name), Rc::clone(desc)))
    }

    fn field(&self, r: &mut Reader<'_>) -> Result<Field> {
        let flags = r.u16()?;
        let (name, desc) = self.name_and_type(r)?;
        let mut constant = 0;
        self.attributes(r, |name, mut body| {
            if name == "ConstantValue" {
                constant = body.u16()?;
            }
            Ok(())
        })?;
        Ok(Field {
            flags,
            name,
            desc,
            constant,
        })
    }

    fn method(&self, r: &mut Reader<'_>) -> Result<Method> {
        let flags = r.u16()?;
        let (name, desc) = self.name_and_type(r)?;
        let mut code = None;
        self.attributes(r, |name, mut body| {
            if name == "Code" {
                let (max_stack, max_locals) = (body.u16()?.into(), body.u16()?.into());
                let len = body.u32()?;
                code = Some(Rc::new(Code {
                    max_stack,
                    max_locals,
                    bytes: body.take(len as usize)?.to_vec(),
                }));
            }
            Ok(())
        })?;
        Ok(Method {
            flags,
            name,
            desc,
            code,
        })
    }

    #[must_use]
    pub fn constant(&self, i: u16) -> &Const {
        self.consts.get(usize::from(i)).unwrap_or(&Const::Nothing)
    }

    #[must_use]
    pub fn text(&self, i: u16) -> Option<&Rc<str>> {
        match self.constant(i) {
            Const::Text(t) => Some(t),
            _ => None,
        }
    }

    #[must_use]
    pub fn class_name(&self, i: u16) -> Option<Rc<str>> {
        match self.constant(i) {
            Const::Class(name) => self.text(*name).cloned(),
            _ => None,
        }
    }

    /// Name and type of a [`Const::NameType`].
    #[must_use]
    pub fn name_type(&self, i: u16) -> Option<(Rc<str>, Rc<str>)> {
        match self.constant(i) {
            Const::NameType(name, desc) => {
                Some((self.text(*name)?.clone(), self.text(*desc)?.clone()))
            }
            _ => None,
        }
    }

    #[must_use]
    pub fn member(&self, i: u16) -> Option<Member> {
        let Const::Member(owner, name_type) = self.constant(i) else {
            return None;
        };
        let (name, desc) = self.name_type(*name_type)?;
        Some(Member {
            owner: self.class_name(*owner)?,
            name,
            desc,
        })
    }
}

fn constants(r: &mut Reader<'_>) -> Result<Vec<Const>> {
    let count = usize::from(r.u16()?);
    let mut all = vec![Const::Nothing];
    while all.len() < count {
        let mut wide = false;
        all.push(match r.u8()? {
            1 => {
                let len = r.u16()?;
                // (Java's own UTF-8 differs in U+0000 and beyond U+FFFF: not in any name)
                Const::Text(String::from_utf8_lossy(r.take(len.into())?).into())
            }
            3 => Const::Int(r.array().map(i32::from_be_bytes)?),
            4 => Const::Float(r.array().map(f32::from_be_bytes)?),
            5 => {
                wide = true;
                Const::Long(r.array().map(i64::from_be_bytes)?)
            }
            6 => {
                wide = true;
                Const::Double(r.array().map(f64::from_be_bytes)?)
            }
            7 => Const::Class(r.u16()?),
            8 => Const::String(r.u16()?),
            9..=11 => Const::Member(r.u16()?, r.u16()?),
            12 => Const::NameType(r.u16()?, r.u16()?),
            15 => Const::Handle(r.u8()?, r.u16()?),
            16 | 19 | 20 => {
                r.u16()?;
                Const::Nothing
            }
            17 | 18 => Const::Dynamic(r.u16()?, r.u16()?),
            _ => return Err(Malformed("unknown constant")),
        });
        if wide {
            all.push(Const::Nothing);
        }
    }
    Ok(all)
}

/// The parameter types of a method descriptor, and what it returns.
#[must_use]
pub fn signature(desc: &str) -> (Vec<&str>, &str) {
    let Some((params, returns)) = desc.strip_prefix('(').and_then(|d| d.split_once(')')) else {
        return (Vec::new(), "V");
    };
    let (mut list, mut rest) = (Vec::new(), params);
    while !rest.is_empty() {
        let dims = rest.bytes().take_while(|b| *b == b'[').count();
        let len = match rest.as_bytes().get(dims) {
            Some(b'L') => rest.find(';').map_or(rest.len(), |i| i + 1),
            Some(b) if b.is_ascii() => dims + 1,
            _ => rest.len(),
        };
        let (one, more) = rest.split_at(len);
        list.push(one);
        rest = more;
    }
    (list, returns)
}
