//! The interpreter on classes of our own (`testdata/Sample.java`) and on damaged ones.

use std::rc::Rc;

use super::class::{ClassFile, Member, signature};
use super::run::{FaultKind, Lambda, Object, Policy, Run, STACK, Value, Vm};

const CLASSES: [(&str, &[u8]); 7] = [
    ("Sample", include_bytes!("testdata/Sample.class")),
    ("Sample$Box", include_bytes!("testdata/Sample$Box.class")),
    ("Sample$Cube", include_bytes!("testdata/Sample$Cube.class")),
    (
        "Sample$Shape",
        include_bytes!("testdata/Sample$Shape.class"),
    ),
    ("Sample$Side", include_bytes!("testdata/Sample$Side.class")),
    (
        "Sample$Side$1",
        include_bytes!("testdata/Sample$Side$1.class"),
    ),
    (
        "Sample$Square",
        include_bytes!("testdata/Sample$Square.class"),
    ),
];

fn policy(name: &str) -> Policy {
    if name.starts_with("Sample") {
        Policy::Yes
    } else {
        Policy::No
    }
}

fn vm(classes: Vec<(&'static str, Vec<u8>)>, steps: u64, room: usize) -> Vm<'static> {
    let source = move |name: &str| {
        let class = classes.iter().find(|c| c.0 == name);
        class.map(|c| c.1.clone())
    };
    Vm::new(Box::new(source), policy, steps, room)
}

fn sample() -> Vm<'static> {
    let classes = CLASSES.iter().map(|(name, b)| (*name, b.to_vec()));
    vm(classes.collect(), 100_000, 100_000)
}

fn call(vm: &mut Vm<'_>, name: &str, desc: &str, args: &[Value]) -> Run<Value> {
    let m = Member {
        owner: "Sample".into(),
        name: name.into(),
        desc: desc.into(),
    };
    vm.call_static(&m, args.to_vec())
}

/// Runs on a stack like the viewer's.
fn on_a_big_stack(f: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().stack_size(STACK);
    thread.spawn(f).unwrap().join().unwrap();
}

/// The right side is what `java Sample` prints.
#[test]
fn it_runs_like_java() {
    on_a_big_stack(|| {
        for (name, printed) in [
            (
                "numbers",
                "785365448334 3.1426406632774277 1.4264055E-4 115043765 44 E 4464 true -3 -1 0 \
                 false 9223372036854775807",
            ),
            ("enums", "TOP=10;BOTTOM=-20;LEFT=32;32"),
            ("objects", "first false 140.5"),
            ("functions", "6 3 4.0 true p-4"),
            ("random", "0 6 1111595775 0.7883235"),
        ] {
            let mut vm = sample();
            let v = call(&mut vm, name, "()Ljava/lang/String;", &[]);
            let text = v.map(|v| vm.str(v));
            assert_eq!(text.unwrap().as_deref(), Some(printed), "{name}");
        }
        let mut vm = sample();
        let rows = call(&mut vm, "table", "(I)[[I", &[Value::Int(2)]).unwrap();
        let row = vm.elements(rows).unwrap()[1];
        assert_eq!(vm.elements(row).unwrap()[2], Value::Int(423));
    });
}

/// What it cannot know, it asks nobody for: loops on that end, and the rest of the method runs.
#[test]
fn unknown_values_do_not_stop_it() {
    on_a_big_stack(|| {
        let mut vm = sample();
        let desc = "(Ljava/lang/Object;)Ljava/lang/String;";
        let v = call(&mut vm, "unknown", desc, &[Value::Unknown]).unwrap();
        assert_eq!(vm.str(v).as_deref(), Some("done"));
        let v = call(&mut vm, "longSwitch", "(I)I", &[Value::Unknown]).unwrap();
        assert_eq!(v, Value::Int(4), "the case of 0");
    });
}

#[test]
fn every_call_comes_to_an_end() {
    on_a_big_stack(|| {
        for (name, desc, args, kind) in [
            ("endless", "()I", vec![], FaultKind::Steps),
            ("deep", "(I)I", vec![Value::Int(0)], FaultKind::Depth),
            ("greedy", "()Ljava/lang/Object;", vec![], FaultKind::Memory),
            (
                "fails",
                "()V",
                vec![],
                FaultKind::Thrown("java/lang/IllegalStateException".into()),
            ),
            (
                "no such method",
                "(I)V",
                vec![Value::Int(0)],
                FaultKind::Steps,
            ),
        ] {
            let mut vm = sample();
            match call(&mut vm, name, desc, &args) {
                Err(e) => assert_eq!((e.kind, &*e.at), (kind, &*format!("Sample.{name}"))),
                Ok(v) => assert_eq!((name, v), ("no such method", Value::Unknown)),
            }
        }
    });
}

/// Function objects that call each other, none of them a method of a class that is run, go no deeper than
/// methods do.
#[test]
fn functions_that_call_functions_have_a_depth() {
    on_a_big_stack(|| {
        let of = |name: &str, desc: &str| Member {
            owner: "java/util/function/Function".into(),
            name: name.into(),
            desc: desc.into(),
        };
        let and_then = of(
            "andThen",
            "(Ljava/util/function/Function;)Ljava/util/function/Function;",
        );
        let apply = of("apply", "(Ljava/lang/Object;)Ljava/lang/Object;");
        let identity = of("identity", "()Ljava/util/function/Function;");
        // f.andThen(identity) again and again, and f::apply of f::apply of ...
        for by_reference in [false, true] {
            for (links, fits) in [(1, true), (100, true), (700_000, false)] {
                let mut vm = vm(Vec::new(), 10_000_000, 10_000_000);
                let last = vm.call_static(&identity, Vec::new()).unwrap();
                let mut f = last;
                for _ in 0..links {
                    f = if by_reference {
                        let (kind, target, bound) = (9, apply.clone(), vec![f]);
                        let l = Lambda {
                            kind,
                            target,
                            bound,
                        };
                        vm.add(Object::Lambda(Rc::new(l))).unwrap()
                    } else {
                        vm.call(&and_then, vec![f, last]).unwrap()
                    };
                }
                let got = vm.apply(f, &[Value::Int(7)]).map_err(|e| e.kind);
                let want = if fits {
                    Ok(Value::Int(7))
                } else {
                    Err(FaultKind::Depth)
                };
                assert_eq!(got, want, "{links} {by_reference}");
                // and it is as good as new
                assert_eq!(vm.apply(last, &[Value::Int(8)]).unwrap(), Value::Int(8));
            }
        }
    });
}

#[test]
fn signatures_are_taken_apart() {
    let (params, returns) = signature("(I[[JLa/B;[Lc;Z)[F");
    assert_eq!(params, ["I", "[[J", "La/B;", "[Lc;", "Z"]);
    assert_eq!(returns, "[F");
    for odd in [
        "",
        "(",
        "()",
        "(L",
        "(L;[",
        "([[",
        "(\u{e9}\u{e9})V",
        "I)V(",
    ] {
        let (params, returns) = signature(odd);
        assert!(params.len() + returns.len() <= odd.len() + 1, "{odd}");
    }
}

/// A class file somebody broke is an error or another class, never a panic, and costs no more than allowed.
#[test]
fn damaged_classes_do_no_harm() {
    on_a_big_stack(|| {
        // xorshift: the same damage in every run
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut random = move |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        for len in 0..CLASSES[4].1.len() {
            assert!(
                ClassFile::parse(&CLASSES[4].1[..len]).is_err(),
                "{len} bytes"
            );
        }
        let mut ran = 0;
        for _ in 0..1500 {
            let mut classes: Vec<_> = CLASSES.iter().map(|(n, b)| (*n, b.to_vec())).collect();
            for _ in 0..=random(3) {
                // (half of it in the class with the methods)
                let at = random(CLASSES.len() * 2).saturating_sub(CLASSES.len());
                let class = &mut classes[at].1;
                for _ in 0..=random(4) {
                    let at = random(class.len());
                    class[at] = match random(4) {
                        0 => 0xFF,
                        1 => 0,
                        2 => class[at] ^ (1 << random(8)),
                        _ => random(256) as u8,
                    };
                }
            }
            let mut vm = vm(classes, 20_000, 50_000);
            for (name, desc) in [
                ("numbers", "()Ljava/lang/String;"),
                ("enums", "()Ljava/lang/String;"),
                ("objects", "()Ljava/lang/String;"),
                ("functions", "()Ljava/lang/String;"),
                ("random", "()Ljava/lang/String;"),
                ("table", "(I)[[I"),
            ] {
                let args = vec![Value::Int(2); usize::from(name == "table")];
                ran += usize::from(call(&mut vm, name, desc, &args).is_ok());
            }
            assert!(vm.objects.len() <= 50_000);
        }
        assert!(ran > 1500, "most damage is not deadly: {ran}");
    });
}
