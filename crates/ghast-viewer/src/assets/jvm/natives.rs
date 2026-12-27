//! The methods of classes the interpreter does not run: the collections and streams, strings, maths,
//! and a few of the client's own that stand for them. Whatever is not here gives an unknown value.

use std::rc::Rc;

use super::class::{Member, signature};
use super::run::{FaultKind, Lambda, Object, Ref, Run, Value, Vm, unknown};

use Value::{Double, Float, Int, Long, Null};

/// Kinds of [`Lambda`] beside those of the class file: gives its argument back, ...
const IDENTITY: u8 = 0;
/// ... calls the first function, then the second with the result, ...
const THEN: u8 = 100;
/// ... turns the result of a condition round.
const NOT: u8 = 101;

/// How deep [`equal`] and [`to_text`] look into things.
const DEPTH: u32 = 8;

/// Calls a method nobody else has.
pub fn call(vm: &mut Vm<'_>, m: &Member, args: &[Value]) -> Run<Value> {
    let (params, returns) = signature(&m.desc);
    if *m.name == *"<init>" {
        if let Some((Value::Ref(object), args)) = args.split_first() {
            construct(vm, *object, &m.owner, args)?;
        }
        return Ok(Null);
    }
    let result = match args.split_first() {
        Some((this, args)) if args.len() == params.len() => of_object(vm, m, returns, *this, args)?,
        _ => of_class(vm, m, &params, args)?,
    };
    Ok(result.unwrap_or(unknown(returns)))
}

/// Function objects of any kind; [`Vm::apply`] for those of the class file.
fn apply(vm: &mut Vm<'_>, f: Value, args: &[Value]) -> Run<Value> {
    vm.apply(f, args)
}

/// The kinds of [`Lambda`] made here.
pub fn call_own(vm: &mut Vm<'_>, l: &Lambda, args: &[Value]) -> Run<Value> {
    match (l.kind, &l.bound[..]) {
        (IDENTITY, _) => Ok(args.first().copied().unwrap_or(Null)),
        (THEN, &[first, second]) => {
            let v = apply(vm, first, args)?;
            apply(vm, second, &[v])
        }
        (NOT, &[f]) => Ok(match apply(vm, f, args)? {
            Int(v) => Int((v == 0).into()),
            v => v,
        }),
        _ => Ok(Value::Unknown),
    }
}

/// The methods every function object has beside its own.
#[must_use]
pub fn of_function(name: &str) -> bool {
    matches!(
        name,
        "andThen" | "compose" | "negate" | "equals" | "hashCode" | "getClass"
    )
}

fn own_lambda(vm: &mut Vm<'_>, kind: u8, bound: Vec<Value>) -> Run<Value> {
    let target = Member {
        owner: "".into(),
        name: "".into(),
        desc: "()V".into(),
    };
    vm.add(Object::Lambda(Rc::new(Lambda {
        kind,
        target,
        bound,
    })))
}

// ---- values

/// Java's `equals`: by content for strings, records, collections and vectors, else the same object.
pub fn equal(vm: &mut Vm<'_>, a: Value, b: Value) -> Run<bool> {
    // (comparing costs steps, so that nobody can make it take long)
    let mut steps = vm.steps;
    let same = equal_to(vm, a, b, DEPTH, &mut steps);
    if steps == 0 {
        return Err(FaultKind::Steps.into());
    }
    vm.steps = steps;
    Ok(same)
}

fn equal_to(vm: &Vm<'_>, a: Value, b: Value, depth: u32, steps: &mut u64) -> bool {
    *steps = steps.saturating_sub(1);
    if a == b {
        return !a.is_unknown();
    }
    let (Some(x), Some(y)) = (vm.get(a), vm.get(b)) else {
        return false;
    };
    if depth == 0 || *steps == 0 {
        return false;
    }
    let mut lists = |x: &[Value], y: &[Value]| {
        let mut pairs = x.iter().zip(y);
        x.len() == y.len() && pairs.all(|(x, y)| equal_to(vm, *x, *y, depth - 1, steps))
    };
    match (x, y) {
        (Object::Text(x), Object::Text(y)) => x == y,
        (Object::Class(x), Object::Class(y)) => x == y,
        (
            Object::Instance {
                class: c,
                fields: x,
                ..
            },
            Object::Instance {
                class: d,
                fields: y,
                ..
            },
        ) => {
            let superclass = vm.classes[*c].file.superclass.as_deref();
            c == d && superclass == Some("java/lang/Record") && lists(x, y)
        }
        (Object::Opaque { class: c, args: x }, Object::Opaque { class: d, args: y }) => {
            c == d && !x.is_empty() && lists(x, y)
        }
        (Object::List(x), Object::List(y)) | (Object::Set(x), Object::Set(y)) => lists(x, y),
        (Object::Entry(k, v), Object::Entry(l, w)) => lists(&[*k, *v], &[*l, *w]),
        _ => false,
    }
}

/// Which of the two ways to write a number Java takes: `1.5`, or `1.5E-4`.
fn real(v: f64, plain: String, scientific: String) -> String {
    if v.is_nan() {
        "NaN".to_string()
    } else if v.is_infinite() {
        let sign = if v < 0.0 { "-" } else { "" };
        format!("{sign}Infinity")
    } else if v == 0.0 || (1e-3..1e7).contains(&v.abs()) {
        plain
    } else {
        match scientific.split_once('E') {
            Some((digits, exponent)) if !digits.contains('.') => format!("{digits}.0E{exponent}"),
            _ => scientific,
        }
    }
}

/// A value as a string; `desc` tells booleans and characters from numbers.
pub fn to_text(vm: &mut Vm<'_>, v: Value, desc: &str) -> Option<String> {
    match v {
        Null => return Some("null".to_string()),
        Int(v) if desc == "Z" => return Some((v != 0).to_string()),
        Int(v) if desc == "C" => {
            return char::from_u32(v as u32).map(String::from);
        }
        Int(v) => return Some(v.to_string()),
        Long(v) => return Some(v.to_string()),
        Float(v) => return Some(real(v.into(), format!("{v:?}"), format!("{v:E}"))),
        Double(v) => return Some(real(v, format!("{v:?}"), format!("{v:E}"))),
        _ => {}
    }
    match vm.get(v)? {
        Object::Text(t) => Some(t.to_string()),
        Object::Builder(t) => Some(t.clone()),
        Object::Class(t) => Some(format!("class {}", t.replace('/', "."))),
        Object::Instance {
            class, constant, ..
        } => {
            let (class, constant) = (*class, constant.as_ref().map(|c| c.0.to_string()));
            let own = vm.methods(class, |name, desc, _| {
                name == "toString" && desc == "()Ljava/lang/String;"
            });
            match own.first() {
                Some(m) => {
                    let text = vm.call(m, vec![v]).ok()?;
                    vm.str(text).map(|t| t.to_string())
                }
                None => constant,
            }
        }
        _ => None,
    }
}

/// Whether an object that is not of a class that is run is one of `class`.
#[must_use]
pub fn is_a(object: &Object, class: &str) -> bool {
    let short = class.rsplit('/').next().unwrap_or(class);
    let list = ["List", "Collection", "Iterable", "SequencedCollection"];
    class == "java/lang/Object"
        || match object {
            Object::Text(_) => ["String", "CharSequence", "Comparable"].contains(&short),
            Object::List(_) => list.contains(&short) || short == "ArrayList",
            Object::Set(_) => short.ends_with("Set") || list[1..].contains(&short),
            Object::Map(_) => short.ends_with("Map"),
            Object::Class(_) => short == "Class",
            Object::Array(_) => class.starts_with('['),
            Object::Opaque { class: own, .. } => **own == *class,
            _ => false,
        }
}

/// The constants of an enum that is run, in their order.
pub fn enum_constants(vm: &mut Vm<'_>, class: &str) -> Run<Option<Vec<Value>>> {
    let Some(id) = vm.class(class) else {
        return Ok(None);
    };
    let desc = format!("L{class};");
    let mut all = Vec::new();
    for (_, of, v) in vm.statics(id)? {
        if *of == *desc
            && let Some(Object::Instance {
                constant: Some((_, i)),
                ..
            }) = vm.get(v)
            && !all.contains(&(*i, v))
        {
            all.push((*i, v));
        }
    }
    all.sort_by_key(|c| c.0);
    Ok(Some(all.into_iter().map(|c| c.1).collect()))
}

fn class_of(vm: &Vm<'_>, v: Value) -> Option<Rc<str>> {
    match vm.get(v)? {
        Object::Class(name) => Some(Rc::clone(name)),
        Object::Instance { class, .. } => Some(Rc::clone(vm.class_name(*class))),
        Object::Opaque { class, .. } => Some(Rc::clone(class)),
        _ => None,
    }
}

fn boolean(b: bool) -> Option<Value> {
    Some(Int(b.into()))
}

fn wide(v: Value) -> Option<f64> {
    match v {
        Int(v) => Some(v.into()),
        Long(v) => Some(v as f64),
        Float(v) => Some(v.into()),
        Double(v) => Some(v),
        _ => None,
    }
}

// ---- constructors

fn random(seed: i64) -> Object {
    Object::Random((seed as u64 ^ 0x5_DEEC_E66D) & ((1 << 48) - 1))
}

fn construct(vm: &mut Vm<'_>, this: Ref, owner: &str, args: &[Value]) -> Run<()> {
    if let Some(Object::Instance { constant, .. }) = vm.objects.get(this) {
        // the constructor of a class that is not run: only Enum's has something to say
        if constant.is_none()
            && owner == "java/lang/Enum"
            && let [name, Int(i)] = *args
            && let Some(name) = vm.str(name)
            && let Some(Object::Instance { constant, .. }) = vm.objects.get_mut(this)
        {
            *constant = Some((name, i));
        }
        return Ok(());
    }
    let short = owner.rsplit('/').next().unwrap_or(owner);
    let library = ["java/util/", "it/unimi/dsi/fastutil/", "com/google/common/"];
    let library = library.iter().any(|l| owner.starts_with(l));
    let given = args.first().and_then(|v| vm.elements(*v));
    let object = match short {
        "Random" => random(match args {
            [Long(seed)] => *seed,
            _ => 0,
        }),
        "StringBuilder" | "StringBuffer" => {
            let text = args.first().and_then(|v| vm.str(*v));
            Object::Builder(text.map_or_else(String::new, |t| t.to_string()))
        }
        "String" => Object::Text(args.first().and_then(|v| vm.str(*v)).unwrap_or_default()),
        "Vector3f" => {
            let v = match *args {
                [] => Some([0.0; 3]),
                [Float(v)] => Some([v; 3]),
                [Float(x), Float(y), Float(z)] => Some([x, y, z]),
                [v] => vector(vm, v),
                _ => None,
            };
            let v = v.map_or([Value::Unknown; 3], |v| v.map(Float));
            Object::Opaque {
                class: owner.into(),
                args: v.to_vec(),
            }
        }
        _ if library && short.ends_with("Map") => {
            let entries = args.first().and_then(|v| match vm.get(*v) {
                Some(Object::Map(m)) => Some(m.clone()),
                _ => None,
            });
            Object::Map(entries.unwrap_or_default())
        }
        _ if library && short.ends_with("Set") => Object::Set(given.unwrap_or_default()),
        _ if library
            && ["List", "Deque", "Queue"]
                .iter()
                .any(|n| short.ends_with(n)) =>
        {
            Object::List(given.unwrap_or_default())
        }
        _ => Object::Opaque {
            class: owner.into(),
            args: args.to_vec(),
        },
    };
    let size = match &object {
        Object::List(l) | Object::Set(l) => l.len(),
        Object::Map(m) => 2 * m.len(),
        Object::Builder(t) => t.len() / 16,
        _ => args.len(),
    };
    vm.pay(size)?;
    if let Some(place) = vm.objects.get_mut(this) {
        *place = object;
    }
    Ok(())
}

/// The three numbers of a vector.
#[must_use]
pub fn vector(vm: &Vm<'_>, v: Value) -> Option<[f32; 3]> {
    match vm.get(v)? {
        Object::Opaque { args, .. } => match args[..] {
            [Float(x), Float(y), Float(z)] => Some([x, y, z]),
            _ => None,
        },
        _ => None,
    }
}

// ---- static methods

/// The elements given to a method that takes a list, an array or single ones.
fn gather(vm: &Vm<'_>, params: &[&str], args: &[Value]) -> Vec<Value> {
    match (params, args) {
        ([one], [list]) if *one != "Ljava/lang/Object;" => {
            vm.elements(*list).unwrap_or_else(|| args.to_vec())
        }
        // (a few single ones, then the rest in an array)
        ([.., last], [single @ .., rest]) if last.starts_with('[') => {
            let rest = vm.elements(*rest).unwrap_or_default();
            [single, &rest[..]].concat()
        }
        _ => args.to_vec(),
    }
}

fn of_class(vm: &mut Vm<'_>, m: &Member, params: &[&str], args: &[Value]) -> Run<Option<Value>> {
    let (package, short) = m.owner.rsplit_once('/').unwrap_or(("", &m.owner));
    match short {
        "Math" | "StrictMath" => return Ok(maths(&m.name, params, args)),
        "Identifier" => return identifier(vm, &m.name, args),
        "Integer" | "Float" | "Double" | "Long" | "Short" | "Byte" | "Boolean" | "Character"
        | "String" => return boxes(vm, short, &m.name, params, args),
        _ => {}
    }
    if !matches!(
        package,
        "java/util"
            | "java/util/stream"
            | "java/util/function"
            | "java/lang"
            | "com/google/common/collect"
            | "com/google/common/base"
            | "net/minecraft/util"
    ) {
        return Ok(None);
    }
    let short = short.strip_prefix("Immutable").unwrap_or(short);
    let object = match (short, &*m.name) {
        ("Iterables", "concat") => {
            // (two to four of them, or a list of lists)
            let mut lists: Vec<_> = args.iter().map(|l| vm.elements(*l)).collect();
            if let [Some(all)] = &lists[..] {
                lists = all.iter().map(|l| vm.elements(*l)).collect();
            }
            let all = lists.into_iter().flatten().collect::<Vec<_>>().concat();
            vm.pay(all.len())?;
            Object::List(all)
        }
        ("List" | "Lists" | "Stream" | "Arrays" | "Optional" | "IntStream", name) => match name {
            "of" | "copyOf" if short == "Arrays" => {
                let (Some(mut l), Some(Int(len))) = (vm.elements(args[0]), args.get(1)) else {
                    return Ok(None);
                };
                let len = usize::try_from(*len).unwrap_or(0);
                if len > l.len() {
                    vm.pay(len)?;
                }
                l.resize(len, Null);
                Object::Array(l)
            }
            "ofNullable" => Object::List(args.iter().copied().filter(|v| *v != Null).collect()),
            "range" | "rangeClosed" => {
                let &[Int(from), Int(to)] = args else {
                    return Ok(None);
                };
                let to = i64::from(to) + i64::from(name == "rangeClosed");
                let len = usize::try_from(to - i64::from(from)).unwrap_or(0);
                vm.pay(len)?;
                Object::List((i64::from(from)..to).map(|i| Int(i as i32)).collect())
            }
            "concat" => {
                let lists = args.iter().map(|l| vm.elements(*l).unwrap_or_default());
                Object::List(lists.collect::<Vec<_>>().concat())
            }
            "fill" => {
                if let &[Value::Ref(r), v] = args
                    && let Some(Object::Array(l)) = vm.objects.get_mut(r)
                {
                    let len = l.len();
                    l.fill(v);
                    vm.work(len)?;
                }
                return Ok(Some(Null));
            }
            "toImmutableList" => return collector(vm, "toList", args),
            "of"
            | "copyOf"
            | "asList"
            | "stream"
            | "builder"
            | "empty"
            | "newArrayList"
            | "newLinkedList"
            | "newCopyOnWriteArrayList"
            | "newArrayListWithCapacity" => {
                if let [Int(_)] = args {
                    Object::List(Vec::new())
                } else {
                    Object::List(gather(vm, params, args))
                }
            }
            _ => return Ok(None),
        },
        ("Set" | "Sets" | "EnumSet" | "SortedSet", name) => match name {
            "allOf" | "noneOf" | "complementOf" => {
                let Some(&of) = args.first() else {
                    return Ok(None);
                };
                let without = vm.elements(of);
                let some = without.as_ref().and_then(|l| l.first().copied());
                let Some(class) = class_of(vm, some.unwrap_or(of)) else {
                    return Ok(None);
                };
                let Some(all) = enum_constants(vm, &class)? else {
                    return Ok(None);
                };
                let without = without.unwrap_or_default();
                let all = all.into_iter();
                Object::Set(match name {
                    "noneOf" => Vec::new(),
                    _ => all.filter(|v| !without.contains(v)).collect(),
                })
            }
            "toImmutableSet" => return collector(vm, "toSet", args),
            _ => {
                let mut set = Vec::new();
                for v in gather(vm, params, args) {
                    if position(vm, &set, v)?.is_none() {
                        set.push(v);
                    }
                }
                Object::Set(set)
            }
        },
        ("Map" | "Maps" | "BiMap" | "EnumBiMap" | "SortedMap", name) => match name {
            "entry" | "immutableEntry" => match *args {
                [k, v] => Object::Entry(k, v),
                _ => return Ok(None),
            },
            "toImmutableMap" => return collector(vm, "toMap", args),
            "ofEntries" => {
                let entries = args.first().and_then(|l| vm.elements(*l));
                Object::Map(entries_of(vm, &entries.unwrap_or_default()))
            }
            "of" => {
                let (pairs, _) = args.as_chunks::<2>();
                Object::Map(pairs.iter().map(|[k, v]| (*k, *v)).collect())
            }
            _ => match args.first().and_then(|v| vm.get(*v)) {
                Some(Object::Map(m)) => Object::Map(m.clone()),
                _ => Object::Map(Vec::new()),
            },
        },
        ("Collections", name) => match (name, args) {
            ("emptyList" | "emptyIterator", _) => Object::List(Vec::new()),
            ("emptySet", _) => Object::Set(Vec::new()),
            ("emptyMap", _) => Object::Map(Vec::new()),
            ("singletonList", _) => Object::List(args.to_vec()),
            ("singleton", _) => Object::Set(args.to_vec()),
            ("singletonMap", &[k, v]) => Object::Map(vec![(k, v)]),
            ("addAll", &[to, list]) => {
                for v in vm.elements(list).unwrap_or_default() {
                    insert(vm, to, v)?;
                }
                return Ok(boolean(true));
            }
            (name, [v, ..]) if name.starts_with("unmodifiable") => return Ok(Some(*v)),
            (name, [v, ..]) if name.starts_with("synchronized") => return Ok(Some(*v)),
            _ => return Ok(None),
        },
        ("Collectors", name) => return collector(vm, name, args),
        ("Comparator", "comparing" | "comparingInt" | "comparingDouble") => Object::Opaque {
            class: "comparator".into(),
            args: args.to_vec(),
        },
        ("Function" | "UnaryOperator", "identity") => {
            return own_lambda(vm, IDENTITY, Vec::new()).map(Some);
        }
        ("Suppliers", "memoize") => return Ok(args.first().copied()),
        ("Preconditions", _) => return Ok(args.first().copied()),
        ("Objects", name) => {
            return Ok(match (name, args) {
                ("equals", &[a, b]) => boolean(equal(vm, a, b)?),
                ("isNull", [v]) => boolean(*v == Null),
                ("nonNull", [v]) => boolean(*v != Null),
                ("hash" | "hashCode", _) => Some(Int(0)),
                ("requireNonNullElse", &[v, other]) => Some(if v == Null { other } else { v }),
                ("requireNonNull", [v, ..]) => Some(*v),
                ("toString", [v, ..]) => match to_text(vm, *v, "") {
                    Some(t) => Some(vm.text(&t)?),
                    None => None,
                },
                _ => None,
            });
        }
        ("System", "arraycopy") => {
            let &[from, Int(at), Value::Ref(to), Int(start), Int(len)] = args else {
                return Ok(Some(Null));
            };
            let place = |i: i32, n: i32| {
                let i = usize::try_from(i).ok()?;
                Some(i..i.checked_add(usize::try_from(n).ok()?)?)
            };
            let part = vm.elements(from).unwrap_or_default();
            vm.work(part.len())?;
            let part = place(at, len).and_then(|r| part.get(r).map(<[Value]>::to_vec));
            if let (Some(part), Some(Object::Array(l))) = (part, vm.objects.get_mut(to))
                && let Some(place) = place(start, len).and_then(|r| l.get_mut(r))
            {
                place.copy_from_slice(&part);
            }
            return Ok(Some(Null));
        }
        ("Enum", "valueOf") => {
            let &[class, name] = args else {
                return Ok(None);
            };
            let (Some(class), Some(name)) = (class_of(vm, class), vm.str(name)) else {
                return Ok(None);
            };
            let all = enum_constants(vm, &class)?.unwrap_or_default();
            return Ok(all.into_iter().find(|v| match vm.get(*v) {
                Some(Object::Instance { constant, .. }) => {
                    constant.as_ref().is_some_and(|c| c.0 == name)
                }
                _ => false,
            }));
        }
        ("RandomSource", name) if name.starts_with("create") => random(match args {
            [Long(seed)] => *seed,
            _ => 0,
        }),
        _ => return Ok(None),
    };
    vm.add(object).map(Some)
}

/// `java.util.stream.Collectors`: kept as a name and arguments for `collect`.
fn collector(vm: &mut Vm<'_>, name: &str, args: &[Value]) -> Run<Option<Value>> {
    let class = format!("collector {name}").into();
    let args = args.to_vec();
    vm.add(Object::Opaque { class, args }).map(Some)
}

fn entries_of(vm: &Vm<'_>, list: &[Value]) -> Vec<(Value, Value)> {
    let entry = |v: &Value| match vm.get(*v) {
        Some(Object::Entry(k, v)) => Some((*k, *v)),
        _ => None,
    };
    list.iter().filter_map(entry).collect()
}

fn maths(name: &str, params: &[&str], args: &[Value]) -> Option<Value> {
    let numbers: Option<Vec<f64>> = args.iter().map(|v| wide(*v)).collect();
    let real = match (name, &numbers?[..]) {
        ("sin", &[a]) => a.sin(),
        ("cos", &[a]) => a.cos(),
        ("tan", &[a]) => a.tan(),
        ("asin", &[a]) => a.asin(),
        ("acos", &[a]) => a.acos(),
        ("atan", &[a]) => a.atan(),
        ("atan2", &[a, b]) => a.atan2(b),
        ("sqrt", &[a]) => a.sqrt(),
        ("pow", &[a, b]) => a.powf(b),
        ("exp", &[a]) => a.exp(),
        ("log", &[a]) => a.ln(),
        ("floor", &[a]) => a.floor(),
        ("ceil", &[a]) => a.ceil(),
        ("signum", &[a]) => {
            if a == 0.0 {
                a
            } else {
                a.signum()
            }
        }
        ("toRadians", &[a]) => a * (std::f64::consts::PI / 180.0),
        ("toDegrees", &[a]) => a * (180.0 / std::f64::consts::PI),
        _ => {
            return match (name, args) {
                ("abs", [Int(a)]) => Some(Int(a.wrapping_abs())),
                ("abs", [Long(a)]) => Some(Long(a.wrapping_abs())),
                ("abs", [Float(a)]) => Some(Float(a.abs())),
                ("abs", [Double(a)]) => Some(Double(a.abs())),
                ("max", [Int(a), Int(b)]) => Some(Int(*a.max(b))),
                ("max", [Long(a), Long(b)]) => Some(Long(*a.max(b))),
                ("max", [Float(a), Float(b)]) => Some(Float(a.max(*b))),
                ("max", [Double(a), Double(b)]) => Some(Double(a.max(*b))),
                ("min", [Int(a), Int(b)]) => Some(Int(*a.min(b))),
                ("min", [Long(a), Long(b)]) => Some(Long(*a.min(b))),
                ("min", [Float(a), Float(b)]) => Some(Float(a.min(*b))),
                ("min", [Double(a), Double(b)]) => Some(Double(a.min(*b))),
                ("clamp", [Float(a), Float(b), Float(c)]) => Some(Float(a.max(*b).min(*c))),
                ("clamp", [Double(a), Double(b), Double(c)]) => Some(Double(a.max(*b).min(*c))),
                ("clamp", [Long(a), Int(b), Int(c)]) => {
                    Some(Int((*a).max((*b).into()).min((*c).into()) as i32))
                }
                ("round", [Float(a)]) => Some(Int((a + 0.5).floor() as i32)),
                ("round", [Double(a)]) => Some(Long((a + 0.5).floor() as i64)),
                ("floorMod", [Int(a), Int(b)]) if *b > 0 => Some(Int(a.rem_euclid(*b))),
                ("floorDiv", [Int(a), Int(b)]) if *b > 0 => Some(Int(a.div_euclid(*b))),
                ("toIntExact", [Long(a)]) => Some(Int(*a as i32)),
                _ => None,
            };
        }
    };
    Some(match params.first() {
        Some(&"F") => Float(real as f32),
        _ => Double(real),
    })
}

fn boxes(
    vm: &mut Vm<'_>,
    owner: &str,
    name: &str,
    params: &[&str],
    args: &[Value],
) -> Run<Option<Value>> {
    let Some(&first) = args.first() else {
        return Ok(None);
    };
    let text = vm.str(first);
    let value = match (owner, name) {
        ("String", "format") => {
            let mut args = args.iter();
            let format = args.find_map(|v| vm.str(*v));
            let list = args.next().and_then(|l| vm.elements(*l));
            let (Some(format), Some(list)) = (format, list) else {
                return Ok(None);
            };
            let mut list = list.into_iter();
            let mut out = String::new();
            let mut parts = format.split('%');
            out += parts.next().unwrap_or_default();
            for part in parts {
                let mut rest = part.chars();
                let v = match rest.next() {
                    Some('s' | 'd') => list.next().and_then(|v| to_text(vm, v, "")),
                    _ => None,
                };
                let Some(v) = v else { return Ok(None) };
                out += &v;
                out += rest.as_str();
            }
            Some(vm.text(&out)?)
        }
        ("String", "join") => {
            let (Some(by), Some(list)) = (text, args.get(1).and_then(|l| vm.elements(*l))) else {
                return Ok(None);
            };
            let list: Option<Vec<String>> = list.iter().map(|v| to_text(vm, *v, "")).collect();
            match list {
                Some(l) => Some(vm.text(&l.join(&by))?),
                None => None,
            }
        }
        ("String", _) | (_, "toString") => {
            match to_text(vm, first, params.first().copied().unwrap_or("")) {
                Some(t) => Some(vm.text(&t)?),
                None => None,
            }
        }
        (_, "valueOf" | "parseInt" | "parseFloat" | "parseDouble" | "parseLong") => match text {
            None => Some(first),
            Some(t) => match owner {
                "Float" => t.parse().ok().map(Float),
                "Double" => t.parse().ok().map(Double),
                "Long" => t.parse().ok().map(Long),
                _ => t.parse().ok().map(Int),
            },
        },
        (_, "floatToIntBits" | "floatToRawIntBits") => match first {
            Float(v) => Some(Int(v.to_bits() as i32)),
            _ => None,
        },
        (_, "intBitsToFloat") => match first {
            Int(v) => Some(Float(f32::from_bits(v as u32))),
            _ => None,
        },
        (_, "doubleToLongBits" | "doubleToRawLongBits") => match first {
            Double(v) => Some(Long(v.to_bits() as i64)),
            _ => None,
        },
        (_, "longBitsToDouble") => match first {
            Long(v) => Some(Double(f64::from_bits(v as u64))),
            _ => None,
        },
        (_, "isNaN") => wide(first).map(|v| Int(v.is_nan().into())),
        _ => None,
    };
    Ok(value)
}

/// `minecraft:` names are kept as strings.
fn identifier(vm: &mut Vm<'_>, name: &str, args: &[Value]) -> Run<Option<Value>> {
    let texts: Option<Vec<Rc<str>>> = args.iter().map(|v| vm.str(*v)).collect();
    let id = match (name, texts.as_deref()) {
        ("withDefaultNamespace", Some([path])) => format!("minecraft:{path}"),
        ("fromNamespaceAndPath", Some([space, path])) => format!("{space}:{path}"),
        ("parse" | "tryParse", Some([id])) if id.contains(':') => id.to_string(),
        ("parse" | "tryParse", Some([id])) => format!("minecraft:{id}"),
        _ => return Ok(None),
    };
    vm.text(&id).map(Some)
}

// ---- methods of objects

fn position(vm: &mut Vm<'_>, list: &[Value], v: Value) -> Run<Option<usize>> {
    for (i, x) in list.iter().enumerate() {
        if equal(vm, *x, v)? {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

/// Adds to a list or set; `false` when the set has it.
fn insert(vm: &mut Vm<'_>, to: Value, v: Value) -> Run<bool> {
    if let Some(Object::Set(l)) = vm.get(to) {
        let l = l.clone();
        if position(vm, &l, v)?.is_some() {
            return Ok(false);
        }
    }
    vm.pay(1)?;
    if let Value::Ref(r) = to
        && let Some(Object::Set(l) | Object::List(l)) = vm.objects.get_mut(r)
    {
        l.push(v);
    }
    Ok(true)
}

fn of_object(
    vm: &mut Vm<'_>,
    m: &Member,
    returns: &str,
    this: Value,
    args: &[Value],
) -> Run<Option<Value>> {
    let name = &*m.name;
    let Value::Ref(r) = this else {
        // a number in a box
        return Ok(match (this, name) {
            (Int(_) | Long(_) | Float(_) | Double(_), name) => match name {
                "intValue" => wide(this).map(|v| Int(v as i32)),
                "floatValue" => this.number().map(Float),
                "doubleValue" => wide(this).map(Double),
                "longValue" => wide(this).map(|v| Long(v as i64)),
                "booleanValue" | "charValue" | "byteValue" | "shortValue" => Some(this),
                "equals" => boolean(args.first() == Some(&this)),
                "hashCode" => Some(Int(0)),
                "toString" => match to_text(vm, this, "") {
                    Some(t) => Some(vm.text(&t)?),
                    None => None,
                },
                _ => None,
            },
            _ => None,
        });
    };
    match (name, args) {
        ("equals", &[other]) => return equal(vm, this, other).map(boolean),
        ("hashCode", []) => return Ok(Some(Int(0))),
        ("toString", []) => {
            return match to_text(vm, this, "") {
                Some(t) => vm.text(&t).map(Some),
                None => Ok(None),
            };
        }
        _ => {}
    }
    match vm.objects.get(r) {
        Some(Object::Instance { constant, .. }) => {
            let number = constant.as_ref().map(|c| c.1);
            let text = constant.as_ref().map(|c| Rc::clone(&c.0));
            match (name, args) {
                ("name", []) => match text {
                    Some(t) => vm.add(Object::Text(t)).map(Some),
                    None => Ok(None),
                },
                ("ordinal", []) => Ok(number.map(Int)),
                ("compareTo", &[other]) => {
                    let other = match vm.get(other) {
                        Some(Object::Instance { constant, .. }) => constant.as_ref().map(|c| c.1),
                        _ => None,
                    };
                    Ok(number.zip(other).map(|(a, b)| Int(a.wrapping_sub(b))))
                }
                ("getClass" | "getDeclaringClass", []) => {
                    let class = class_of(vm, this).unwrap_or_default();
                    vm.add(Object::Class(class)).map(Some)
                }
                _ => Ok(None),
            }
        }
        Some(Object::Opaque { args: values, .. }) => {
            let axis = ["x", "y", "z"].iter().position(|a| *a == name);
            let axis = axis.filter(|_| values.len() == 3 && args.is_empty());
            Ok(axis.map(|i| values[i]))
        }
        Some(Object::Text(_)) => of_text(vm, this, name, args),
        Some(Object::Builder(_)) => of_builder(vm, r, &m.desc, name, args),
        Some(Object::Class(class)) => {
            let class = Rc::clone(class);
            match name {
                "getEnumConstants" => match enum_constants(vm, &class)? {
                    Some(all) => vm.add(Object::Array(all)).map(Some),
                    None => Ok(None),
                },
                "desiredAssertionStatus" => Ok(boolean(false)),
                "getSimpleName" => {
                    let short = class.rsplit(['/', '$']).next().unwrap_or_default();
                    vm.text(short).map(Some)
                }
                "getName" => vm.text(&class.replace('/', ".")).map(Some),
                "cast" => Ok(args.first().copied()),
                _ => Ok(None),
            }
        }
        Some(Object::Entry(k, v)) => Ok(match name {
            "getKey" | "getIntKey" => Some(*k),
            "getValue" => Some(*v),
            _ => None,
        }),
        Some(Object::Iterator(l, at)) => {
            let (next, at) = (l.get(*at).copied(), *at);
            match name {
                "hasNext" => Ok(boolean(next.is_some())),
                "next" | "nextInt" => {
                    if let Some(Object::Iterator(_, i)) = vm.objects.get_mut(r) {
                        *i = at.saturating_add(1);
                    }
                    Ok(next)
                }
                _ => Ok(None),
            }
        }
        Some(Object::Random(state)) => {
            let mut state = *state;
            let v = next_random(vm, &mut state, name, args)?;
            if let Some(place) = vm.objects.get_mut(r) {
                *place = Object::Random(state);
            }
            Ok(v)
        }
        Some(Object::Lambda(_)) => match (name, args) {
            ("andThen", &[then]) => own_lambda(vm, THEN, vec![this, then]).map(Some),
            ("compose", &[first]) => own_lambda(vm, THEN, vec![first, this]).map(Some),
            ("negate", []) => own_lambda(vm, NOT, vec![this]).map(Some),
            _ => Ok(None),
        },
        Some(Object::Array(l)) => match name {
            "clone" => {
                let l = l.clone();
                vm.add(Object::Array(l)).map(Some)
            }
            _ => Ok(None),
        },
        Some(Object::Map(_)) => of_map(vm, r, returns, name, args),
        Some(Object::List(_) | Object::Set(_)) => of_list(vm, r, returns, name, args),
        Some(Object::Symbol { .. }) | None => Ok(None),
    }
}

fn next_random(vm: &mut Vm<'_>, state: &mut u64, name: &str, args: &[Value]) -> Run<Option<Value>> {
    let mut next = |bits: u32| {
        *state = state.wrapping_mul(0x5_DEEC_E66D).wrapping_add(0xB) & ((1 << 48) - 1);
        (*state >> (48 - bits)) as i32
    };
    Ok(match (name, args) {
        ("nextInt", []) => Some(Int(next(32))),
        ("nextInt", &[Int(n)]) if n > 0 => {
            if n & (n - 1) == 0 {
                return Ok(Some(Int(
                    ((i64::from(n) * i64::from(next(31))) >> 31) as i32
                )));
            }
            loop {
                vm.work(1)?;
                let bits = next(31);
                let v = bits % n;
                if bits.wrapping_sub(v).wrapping_add(n - 1) >= 0 {
                    return Ok(Some(Int(v)));
                }
            }
        }
        ("nextFloat", []) => Some(Float(next(24) as f32 / (1 << 24) as f32)),
        ("nextBoolean", []) => Some(Int(next(1) & 1)),
        ("nextDouble", []) => {
            let high = i64::from(next(26)) << 27;
            Some(Double(
                (high + i64::from(next(27))) as f64 / (1u64 << 53) as f64,
            ))
        }
        _ => None,
    })
}

fn of_builder(
    vm: &mut Vm<'_>,
    this: Ref,
    desc: &str,
    name: &str,
    args: &[Value],
) -> Run<Option<Value>> {
    let (params, _) = signature(desc);
    match (name, args) {
        ("append", &[v]) => {
            let Some(text) = to_text(vm, v, params.first().copied().unwrap_or("")) else {
                // (its text is not known any more)
                vm.objects[this] = Object::Opaque {
                    class: "java/lang/StringBuilder".into(),
                    args: Vec::new(),
                };
                return Ok(Some(Value::Ref(this)));
            };
            vm.pay(text.len() / 16 + 1)?;
            if let Some(Object::Builder(t)) = vm.objects.get_mut(this) {
                *t += &text;
            }
            Ok(Some(Value::Ref(this)))
        }
        ("length", []) => Ok(match vm.objects.get(this) {
            Some(Object::Builder(t)) => Some(Int(t.len() as i32)),
            _ => None,
        }),
        _ => Ok(None),
    }
}

fn of_text(vm: &mut Vm<'_>, this: Value, name: &str, args: &[Value]) -> Run<Option<Value>> {
    let Some(text) = vm.str(this) else {
        return Ok(None);
    };
    vm.work(text.len() / 16)?;
    let first = args.first().and_then(|v| vm.str(*v));
    let (space, path) = text.split_once(':').unwrap_or(("minecraft", &text));
    let index = |v: Option<&Value>| match v {
        Some(Int(i)) => usize::try_from(*i).ok(),
        _ => None,
    };
    let result: String = match (name, first.as_deref()) {
        ("getPath", _) => path.to_string(),
        ("getNamespace", _) => space.to_string(),
        ("withPath", Some(path)) => format!("{space}:{path}"),
        ("withPath", None) => {
            let Some(&f) = args.first() else {
                return Ok(None);
            };
            let space = space.to_string();
            let path = vm.text(path)?;
            let path = vm.apply(f, &[path])?;
            let Some(path) = vm.str(path) else {
                return Ok(None);
            };
            format!("{space}:{path}")
        }
        ("withPrefix", Some(prefix)) => format!("{space}:{prefix}{path}"),
        ("withSuffix", Some(suffix)) => format!("{space}:{path}{suffix}"),
        ("concat", Some(more)) => format!("{text}{more}"),
        ("toLowerCase", _) => text.to_lowercase(),
        ("toUpperCase", _) => text.to_uppercase(),
        ("trim" | "strip", _) => text.trim().to_string(),
        ("intern", _) => return Ok(Some(this)),
        ("replace", Some(from)) => {
            let Some(to) = args.get(1).and_then(|v| vm.str(*v)) else {
                return Ok(None);
            };
            text.replace(from, &to)
        }
        ("substring", _) => {
            let (from, to) = (index(args.first()), index(args.get(1)));
            let to = if args.len() == 2 {
                to
            } else {
                Some(text.len())
            };
            let part = from.zip(to).and_then(|(from, to)| text.get(from..to));
            let Some(part) = part else { return Ok(None) };
            part.to_string()
        }
        (name, first) => {
            return Ok(match (name, first) {
                ("length", _) => Some(Int(text.len() as i32)),
                ("isEmpty", _) => boolean(text.is_empty()),
                ("startsWith", Some(t)) => boolean(text.starts_with(t)),
                ("endsWith", Some(t)) => boolean(text.ends_with(t)),
                ("contains", Some(t)) => boolean(text.contains(t)),
                ("equalsIgnoreCase", Some(t)) => boolean(text.eq_ignore_ascii_case(t)),
                ("indexOf", Some(t)) => Some(Int(text.find(t).map_or(-1, |i| i as i32))),
                ("indexOf", None) => match args {
                    [Int(c)] => {
                        let c = char::from_u32(*c as u32);
                        let at = c.and_then(|c| text.find(c));
                        Some(Int(at.map_or(-1, |i| i as i32)))
                    }
                    _ => None,
                },
                ("charAt", _) => {
                    let c = index(args.first()).and_then(|i| text.as_bytes().get(i));
                    c.map(|c| Int((*c).into()))
                }
                _ => None,
            });
        }
    };
    vm.text(&result).map(Some)
}

fn of_map(
    vm: &mut Vm<'_>,
    this: Ref,
    returns: &str,
    name: &str,
    args: &[Value],
) -> Run<Option<Value>> {
    let Some(Object::Map(map)) = vm.objects.get(this) else {
        return Ok(None);
    };
    match name {
        "size" => return Ok(Some(Int(map.len() as i32))),
        "isEmpty" => return Ok(boolean(map.is_empty())),
        "build" | "buildOrThrow" | "buildKeepingLast" | "clone" => {
            return Ok(Some(Value::Ref(this)));
        }
        _ => {}
    }
    vm.work(map.len())?;
    let Some(Object::Map(map)) = vm.objects.get(this) else {
        return Ok(None);
    };
    let keys: Vec<Value> = map.iter().map(|e| e.0).collect();
    let values: Vec<Value> = map.iter().map(|e| e.1).collect();
    let object = match name {
        "keySet" | "navigableKeySet" => Object::Set(keys),
        "values" => Object::List(values),
        "entrySet" | "int2ObjectEntrySet" => {
            let mut set = Vec::new();
            for (k, v) in keys.into_iter().zip(values) {
                set.push(vm.add(Object::Entry(k, v))?);
            }
            Object::Set(set)
        }
        "forEach" => {
            if let Some(&f) = args.first() {
                for (k, v) in keys.into_iter().zip(values) {
                    vm.apply(f, &[k, v])?;
                }
            }
            return Ok(Some(Null));
        }
        "clear" => {
            vm.objects[this] = Object::Map(Vec::new());
            return Ok(Some(Null));
        }
        "putAll" => {
            let from = match args.first().and_then(|m| vm.get(*m)) {
                Some(Object::Map(m)) => m.clone(),
                _ => Vec::new(),
            };
            for (k, v) in from {
                put(vm, this, k, v)?;
            }
            let builder = returns != "V";
            return Ok(Some(if builder { Value::Ref(this) } else { Null }));
        }
        "containsValue" => {
            let has = match args.first() {
                Some(v) => position(vm, &values, *v)?.is_some(),
                None => false,
            };
            return Ok(boolean(has));
        }
        _ => {
            let Some(&key) = args.first() else {
                return Ok(None);
            };
            let old = position(vm, &keys, key)?.map(|i| values[i]);
            return Ok(match (name, args) {
                ("get", _) => Some(old.unwrap_or(Null)),
                ("getOrDefault", [_, other]) => Some(old.unwrap_or(*other)),
                ("containsKey", _) => boolean(old.is_some()),
                ("put" | "forcePut" | "replace", [_, v]) => {
                    put(vm, this, key, *v)?;
                    // (a builder gives itself back)
                    let builder = returns.ends_with("Builder;");
                    Some(if builder {
                        Value::Ref(this)
                    } else {
                        old.unwrap_or(Null)
                    })
                }
                ("putIfAbsent", [_, v]) => {
                    if old.is_none_or(|v| v == Null) {
                        put(vm, this, key, *v)?;
                    }
                    Some(old.unwrap_or(Null))
                }
                ("computeIfAbsent", [_, f]) => match old.filter(|v| *v != Null) {
                    Some(v) => Some(v),
                    None => {
                        let v = vm.apply(*f, &[key])?;
                        put(vm, this, key, v)?;
                        Some(v)
                    }
                },
                ("remove", _) => {
                    let at = position(vm, &keys, key)?;
                    if let (Some(i), Some(Object::Map(m))) = (at, vm.objects.get_mut(this))
                        && i < m.len()
                    {
                        m.remove(i);
                    }
                    Some(old.unwrap_or(Null))
                }
                _ => None,
            });
        }
    };
    vm.add(object).map(Some)
}

fn put(vm: &mut Vm<'_>, map: Ref, key: Value, v: Value) -> Run<()> {
    let keys: Vec<Value> = match vm.objects.get(map) {
        Some(Object::Map(m)) => m.iter().map(|e| e.0).collect(),
        _ => return Ok(()),
    };
    let at = position(vm, &keys, key)?;
    vm.pay(2)?;
    if let Some(Object::Map(m)) = vm.objects.get_mut(map) {
        match at.and_then(|i| m.get_mut(i)) {
            Some(entry) => entry.1 = v,
            None => m.push((key, v)),
        }
    }
    Ok(())
}

/// Lists, sets, streams and optionals: all the same here.
#[allow(clippy::too_many_lines)] // (one arm per method)
fn of_list(
    vm: &mut Vm<'_>,
    this: Ref,
    returns: &str,
    name: &str,
    args: &[Value],
) -> Run<Option<Value>> {
    let me = Some(Value::Ref(this));
    let Some(Object::List(list) | Object::Set(list)) = vm.objects.get(this) else {
        return Ok(None);
    };
    match (name, args) {
        ("size" | "count", []) if returns == "J" => return Ok(Some(Long(list.len() as i64))),
        ("size", []) => return Ok(Some(Int(list.len() as i32))),
        ("isEmpty", []) => return Ok(boolean(list.is_empty())),
        ("isPresent", []) => return Ok(boolean(!list.is_empty())),
        ("get" | "getInt", [Int(i)]) => {
            let v = usize::try_from(*i).ok().and_then(|i| list.get(i));
            return Ok(v.copied());
        }
        ("get" | "getFirst" | "first" | "orElseThrow" | "getAsInt", _) => {
            return Ok(list.first().copied());
        }
        ("getLast" | "last", []) => return Ok(list.last().copied()),
        ("orElse", [other]) => return Ok(Some(list.first().copied().unwrap_or(*other))),
        ("build" | "stream" | "parallelStream" | "boxed" | "sequential" | "clone", []) => {
            return Ok(me);
        }
        ("add" | "addLast" | "offer" | "push" | "addFirst", &[v]) if returns.len() == 1 => {
            return insert(vm, Value::Ref(this), v).map(boolean);
        }
        _ => {}
    }
    vm.work(list.len())?;
    let Some(Object::List(list) | Object::Set(list)) = vm.objects.get(this) else {
        return Ok(None);
    };
    let list = list.clone();
    let mut out = Vec::new();
    match (name, args) {
        ("add" | "addAll" | "addAllFirst", _) => {
            // of builders, with single values or a list; and into the middle of a list
            if let &[Int(at), v] = args {
                vm.pay(1)?;
                if let Some(Object::List(l)) = vm.objects.get_mut(this)
                    && let Some(at) = usize::try_from(at).ok().filter(|at| *at <= l.len())
                {
                    l.insert(at, v);
                }
                return Ok(Some(Null));
            }
            for v in args {
                match vm.elements(*v).filter(|_| name != "add" || returns != "Z") {
                    Some(l) => {
                        for v in l {
                            insert(vm, Value::Ref(this), v)?;
                        }
                    }
                    None => {
                        insert(vm, Value::Ref(this), *v)?;
                    }
                }
            }
            return Ok(if returns == "Z" { boolean(true) } else { me });
        }
        ("set", &[Int(i), v]) => {
            if let Some(Object::List(l)) = vm.objects.get_mut(this)
                && let Some(place) = usize::try_from(i).ok().and_then(|i| l.get_mut(i))
            {
                return Ok(Some(std::mem::replace(place, v)));
            }
            return Ok(None);
        }
        ("clear", []) => {
            if let Some(Object::List(l) | Object::Set(l)) = vm.objects.get_mut(this) {
                l.clear();
            }
            return Ok(Some(Null));
        }
        ("remove", [v]) => {
            let at = match (v, returns) {
                (Int(i), r) if r != "Z" => usize::try_from(*i).ok().filter(|i| *i < list.len()),
                _ => position(vm, &list, *v)?,
            };
            if let (Some(at), Some(Object::List(l) | Object::Set(l))) =
                (at, vm.objects.get_mut(this))
            {
                l.remove(at);
            }
            return Ok(match returns {
                "Z" => boolean(at.is_some()),
                _ => at.map(|i| list[i]),
            });
        }
        ("contains", &[v]) => return Ok(boolean(position(vm, &list, v)?.is_some())),
        ("indexOf", &[v]) => {
            let at = position(vm, &list, v)?;
            return Ok(Some(Int(at.map_or(-1, |i| i as i32))));
        }
        ("containsAll", &[other]) => {
            for v in vm.elements(other).unwrap_or_default() {
                if position(vm, &list, v)?.is_none() {
                    return Ok(boolean(false));
                }
            }
            return Ok(boolean(true));
        }
        ("iterator" | "listIterator", _) => {
            return vm.add(Object::Iterator(list, 0)).map(Some);
        }
        ("forEach" | "forEachOrdered" | "ifPresent" | "peek", &[f]) => {
            for v in list {
                vm.apply(f, &[v])?;
            }
            return Ok(if returns == "V" { Some(Null) } else { me });
        }
        ("orElseGet", &[f]) => {
            return match list.first() {
                Some(v) => Ok(Some(*v)),
                None => vm.apply(f, &[]).map(Some),
            };
        }
        ("anyMatch" | "allMatch" | "noneMatch", &[f]) => {
            let wanted = name != "allMatch";
            for v in list {
                if (vm.apply(f, &[v])? == Int(1)) == wanted {
                    return Ok(boolean(name == "anyMatch"));
                }
            }
            return Ok(boolean(name != "anyMatch"));
        }
        ("toArray", _) => return vm.add(Object::Array(list)).map(Some),
        ("toList" | "asList", []) => out = list,
        ("map" | "mapToObj" | "mapToInt" | "mapToDouble", &[f]) => {
            for v in list {
                out.push(vm.apply(f, &[v])?);
            }
        }
        ("flatMap" | "flatMapToInt", &[f]) => {
            for v in list {
                let inner = vm.apply(f, &[v])?;
                out.extend(vm.elements(inner).unwrap_or_default());
            }
        }
        ("filter", &[f]) => {
            for v in list {
                if vm.apply(f, &[v])? == Int(1) {
                    out.push(v);
                }
            }
        }
        ("distinct", []) => {
            for v in list {
                if position(vm, &out, v)?.is_none() {
                    out.push(v);
                }
            }
        }
        ("limit", &[Long(n)]) => {
            out = list;
            out.truncate(usize::try_from(n).unwrap_or(0));
        }
        ("skip", &[Long(n)]) => {
            out = list
                .into_iter()
                .skip(usize::try_from(n).unwrap_or(0))
                .collect();
        }
        ("subList", &[Int(from), Int(to)]) => {
            let range = usize::try_from(from).ok().zip(usize::try_from(to).ok());
            let part = range.and_then(|(from, to)| list.get(from..to));
            let Some(part) = part else { return Ok(None) };
            out = part.to_vec();
        }
        ("reversed", []) => out = list.into_iter().rev().collect(),
        ("findFirst" | "findAny", []) => out = list.into_iter().take(1).collect(),
        ("sorted" | "sort", _) => {
            // by the numbers a comparator's function gives; any other order is left as it is
            let by = args.first().and_then(|c| match vm.get(*c) {
                Some(Object::Opaque { class, args }) if **class == *"comparator" => {
                    args.first().copied()
                }
                _ => None,
            });
            let mut keyed = Vec::new();
            for v in list {
                let key = match by {
                    Some(f) => vm.apply(f, &[v])?,
                    None => Int(0),
                };
                keyed.push((wide(key).unwrap_or(0.0), v));
            }
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
            out = keyed.into_iter().map(|e| e.1).collect();
            if name == "sort" {
                vm.objects[this] = Object::List(out);
                return Ok(Some(Null));
            }
        }
        ("collect", &[collector, ..]) => return collect(vm, collector, list),
        _ => return Ok(None),
    }
    vm.add(Object::List(out)).map(Some)
}

fn collect(vm: &mut Vm<'_>, collector: Value, list: Vec<Value>) -> Run<Option<Value>> {
    let Some(Object::Opaque { class, args }) = vm.get(collector) else {
        return Ok(None);
    };
    let (class, args) = (Rc::clone(class), args.clone());
    match (class.strip_prefix("collector "), &args[..]) {
        (Some("toMap" | "toUnmodifiableMap"), &[key, value, ..]) => {
            let map = vm.add(Object::Map(Vec::new()))?;
            for v in list {
                let (k, v) = (vm.apply(key, &[v])?, vm.apply(value, &[v])?);
                if let Value::Ref(map) = map {
                    put(vm, map, k, v)?;
                }
            }
            Ok(Some(map))
        }
        (Some("toSet" | "toUnmodifiableSet"), _) => {
            let set = vm.add(Object::Set(Vec::new()))?;
            for v in list {
                insert(vm, set, v)?;
            }
            Ok(Some(set))
        }
        (Some("toList" | "toUnmodifiableList" | "toCollection"), _) => {
            vm.add(Object::List(list)).map(Some)
        }
        _ => Ok(None),
    }
}
