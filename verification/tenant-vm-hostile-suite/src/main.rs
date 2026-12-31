//! The shared hostile tenant suite, run from a Rust process on the shared tenant-VM core.
mod core;

use core::{Actor, Guest, Host};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const REQUIRED_API_VERSION: u32 = 1;
const ROUNDS: usize = 5;

struct Case {
    name: String,
    op: i64,
    a: i64,
    b: i64,
    deadline_ms: u32,
    status: String,
    reason: String,
    reply: String,
}

struct Suite {
    host: Host,
    guest: Guest,
    failures: AtomicUsize,
}

fn number(text: &str, peer: i64) -> i64 {
    if text == "@peer" {
        return peer;
    }
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok().map(|v| v as i64),
        None => text.parse().ok(),
    }
    .unwrap_or_else(|| panic!("bad number in cases: {text}"))
}

fn read_cases(path: &str, peer: i64) -> Vec<Case> {
    let text = std::fs::read_to_string(path).expect("read cases");
    let cases: Vec<Case> = text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let c: Vec<&str> = line.split('\t').collect();
            assert_eq!(c.len(), 8, "bad case: {line}");
            Case {
                name: c[0].into(),
                op: number(c[1], peer),
                a: number(c[2], peer),
                b: number(c[3], peer),
                deadline_ms: c[4].parse().expect("deadline"),
                status: c[5].into(),
                reason: c[6].into(),
                reply: c[7].into(),
            }
        })
        .collect();
    assert!(!cases.is_empty(), "no cases");
    cases
}

fn allowed(list: &str, name: &str) -> bool {
    list.split('|').any(|item| item == name)
}

impl Suite {
    fn fail(&self, message: String) -> bool {
        eprintln!("  FAIL {message}");
        self.failures.fetch_add(1, Ordering::Relaxed);
        false
    }

    fn turn(&self, actor: Actor, op: i64, a: i64, b: i64) -> (&'static str, i64) {
        let input: Vec<u8> = [op, a, b]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let mut output = [0; 8];
        let (status, length) = self.host.call(actor, &input, &mut output);
        if status == "Ok" && length != 8 {
            return ("short reply", 0);
        }
        (status, i64::from_le_bytes(output))
    }

    fn neighbour_unharmed(&self, neighbour: Actor, state: &mut i64, after: &str) {
        *state += 1;
        let got = self.turn(neighbour, 0, 1, 0);
        if got != ("Ok", *state) {
            self.fail(format!(
                "{after}: the neighbour got {got:?}, want state {state}"
            ));
        }
    }

    fn run_case(&self, c: &Case, tenant: &str) -> bool {
        let name = &c.name;
        let vm = match self.host.open(tenant, self.guest, c.deadline_ms) {
            Ok(vm) => vm,
            Err(status) => return self.fail(format!("{name}: open: {status}")),
        };
        let actor = match self.host.spawn(vm, 0) {
            Ok(actor) => actor,
            Err(status) => return self.fail(format!("{name}: spawn: {status}")),
        };
        let mut ok = true;
        let (status, reply) = self.turn(actor, c.op, c.a, c.b);
        if !allowed(&c.status, status) {
            ok = self.fail(format!("{name}: status {status}, want {}", c.status));
        }
        let reply_ok = match c.reply.as_str() {
            "*" | "-" => true,
            "nonzero" => reply != 0,
            want => reply == number(want, 0),
        };
        if !reply_ok {
            ok = self.fail(format!("{name}: reply {reply}, want {}", c.reply));
        }
        if c.reason == "-" {
            let (status, _) = self.turn(actor, 0, 0, 0);
            if status != "Ok" {
                ok = self.fail(format!("{name}: the tenant should live on, got {status}"));
            }
            self.host.kill(vm);
            self.host.wait_closed(vm);
        } else {
            if status == "Ok" {
                self.host.kill(vm); // already a failure; do not wait forever
            }
            let reason = self.host.wait_closed(vm);
            if !allowed(&c.reason, reason) {
                ok = self.fail(format!("{name}: ended by {reason}, want {}", c.reason));
            }
        }
        // SAFETY: only this function has these two handles, and it is done with them.
        unsafe { self.host.free_tenant(vm, actor) };
        ok
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert_eq!(args.len(), 4, "usage: GUEST_LIBRARY SHA256 CASES_TSV");
    assert!(
        core::api_version() >= REQUIRED_API_VERSION,
        "libtenantvm is too old"
    );
    let wrong_digest = core::load(&args[1], &"0".repeat(64)).is_some();
    let suite = Suite {
        guest: core::load(&args[1], &args[2]).expect("the guest was refused"),
        host: Host::new(8, 1000).expect("no host"),
        failures: AtomicUsize::new(0),
    };
    if wrong_digest {
        suite.fail("a wrong digest was accepted".into());
    }

    let vm = suite
        .host
        .open("neighbour", suite.guest, 2000)
        .expect("open the neighbour");
    let neighbour = suite.host.spawn(vm, 0).expect("spawn the neighbour");
    let mut state = 0x5ec4e7;
    assert_eq!(
        suite.turn(neighbour, 0, state, 0),
        ("Ok", state),
        "the neighbour's first turn"
    );
    let (status, peer) = suite.turn(neighbour, 9, 0, 0);
    assert!(
        status == "Ok" && peer != 0,
        "the neighbour's spawn: {status}"
    );

    let cases = read_cases(&args[3], peer);
    for c in &cases {
        let ok = suite.run_case(c, "attacker");
        println!("  {:28} {}", c.name, if ok { "ok" } else { "FAILED" });
        suite.neighbour_unharmed(neighbour, &mut state, &c.name);
    }

    let mut turns = 0;
    std::thread::scope(|scope| {
        let suite = &suite;
        let attackers: Vec<_> = cases
            .iter()
            .map(|c| {
                scope.spawn(move || {
                    for round in 0..ROUNDS {
                        suite.run_case(c, &format!("{}.{round}", c.name));
                    }
                })
            })
            .collect();
        while attackers.iter().any(|attacker| !attacker.is_finished()) {
            suite.neighbour_unharmed(neighbour, &mut state, "all at once");
            turns += 1;
        }
    });
    println!(
        "  {} attackers at once, {ROUNDS} rounds: the neighbour did {turns} correct turns meanwhile",
        cases.len()
    );

    let (status, _) = suite.host.call(neighbour, &vec![0; 1 << 20], &mut []);
    if status != "PayloadTooLarge" {
        suite.fail(format!("large payload: {status}"));
    }
    if suite.host.spawn(vm, 1).err() != Some("BadKind") {
        suite.fail("a kind the module does not have was not refused".into());
    }
    if suite.host.open("neighbour", suite.guest, 2000).err() != Some("DuplicateTenant") {
        suite.fail("a second tenant with the same name was not refused".into());
    }

    let spinning = suite
        .host
        .open("spinning", suite.guest, 60_000)
        .expect("open the spinning tenant");
    let spinner = suite
        .host
        .spawn(spinning, 0)
        .expect("spawn the spinning actor");
    std::thread::scope(|scope| {
        let caller = scope.spawn(|| suite.turn(spinner, 6, 0, 0).0);
        std::thread::sleep(Duration::from_millis(50));
        suite.host.kill(spinning);
        let reason = suite.host.wait_closed(spinning);
        if reason != "HostKill" {
            suite.fail(format!("kill: {reason}"));
        }
        let status = caller.join().expect("the caller");
        if status != "TenantFailed" {
            suite.fail(format!("the killed turn returned {status}"));
        }
    });
    suite.neighbour_unharmed(neighbour, &mut state, "kill");

    // SAFETY: every thread that used a handle has ended.
    unsafe {
        suite
            .host
            .free(suite.guest, &[spinning, vm], &[spinner, neighbour])
    };
    let failures = suite.failures.load(Ordering::Relaxed);
    if failures != 0 {
        println!("HOSTILE_SUITE_FAIL: {failures}");
        std::process::exit(1);
    }
    println!("HOSTILE_SUITE_PASS: {} cases", cases.len());
}
