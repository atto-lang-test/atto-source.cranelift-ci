//! `option.map(f)`, `result.and_then(f)` and the other methods of `Option` and
//! `Result` whose bodies are shared Atto functions. atto-common-source lists them
//! in contracts/virtual-members-v1; the bodies are `alloc/option_with` and
//! `alloc/result_with`.
//!
//! `value.map(f)` is a call of the shared `map(value, f)`. A program that may use
//! such a method gets the two files as units of its own, like the built-in pairs.
//! They are generic functions, so the call is an open site (`inference`), and its
//! answer puts the value in front of the other arguments.
use super::*;
use std::sync::OnceLock;

const FILES: [(Of, &str); 2] = [
    (
        Of::Option,
        include_str!("../../stdlib/alloc/option_with.atto"),
    ),
    (
        Of::Result,
        include_str!("../../stdlib/alloc/result_with.atto"),
    ),
];

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Of {
    Option,
    Result,
}

/// How the value that has the method is passed.
#[derive(Clone, Copy)]
pub(super) enum Receiver {
    /// A value that nothing else owns.
    Given,
    /// The method takes the value of a name or a field.
    Taken,
    /// It holds only values that copy, so the name keeps it.
    Copied,
}

/// The names in the two files.
fn names() -> &'static HashSet<&'static str> {
    static NAMES: OnceLock<HashSet<&'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let lines = FILES.iter().flat_map(|(_, source)| source.lines());
        lines
            .filter_map(|line| line.trim_start().strip_prefix("pub fnc "))
            .filter_map(|rest| rest.split(['<', '(']).next())
            .collect()
    })
}

/// No program can write this name, so it cannot hide one of its own.
const MARK: &str = "$member";
pub(super) fn local(of: Of, receiver: Receiver, copy: &str) -> String {
    let how = match receiver {
        Receiver::Given => "given",
        Receiver::Taken => "take!",
        Receiver::Copied => "copy!",
    };
    format!("{MARK} {how} {of:?} {copy}")
}
/// Makes `value.<shared>(rest)` the call `<shared>(value, rest)`.
pub(super) fn pass_receiver(callee: &mut Expr, arguments: &mut Vec<Expr>) {
    let Expr::Member(_, name) = callee else {
        return;
    };
    let Some(how) = name.strip_prefix(MARK).and_then(|rest| rest.get(1..6)) else {
        return;
    };
    let how = how.to_owned();
    let function = Expr::Name(std::mem::take(name));
    let Expr::Member(value, _) = std::mem::replace(callee, function) else {
        unreachable!()
    };
    arguments.insert(
        0,
        match how.as_str() {
            "given" => *value,
            _ => Expr::Prefix(how, value),
        },
    );
}

impl Parser {
    /// Whether the file has `.map(` or another of these names.
    pub(super) fn calls_members(&self) -> bool {
        self.tokens.windows(3).any(|next| {
            next[0] == "."
                && matches!(next[2].as_str(), "(" | "<")
                && names().contains(next[1].as_str())
        })
    }
}

impl ModuleGraph {
    /// Adds the shared methods, if a file may use one.
    pub(super) fn add_members(&mut self) -> Result<(), String> {
        if !self.units.iter().any(|unit| unit.calls_members) {
            return Ok(());
        }
        for (of, source) in FILES {
            let mut unit = Parser::new(source, &[])?.unit(false, true)?;
            unit.built_in = true;
            unit.members_of = Some(of);
            self.units.push(unit);
        }
        Ok(())
    }
}

impl Checker<'_> {
    /// The unit with the body of `ty.name(...)`, if that is a shared function.
    pub(super) fn shared_member(&self, ty: Ty, name: &str, arity: usize) -> Option<(Of, usize)> {
        let of = match ty {
            Ty::Option(_) => Of::Option,
            Ty::Result(_) => Of::Result,
            _ => return None,
        };
        // This one only reads the value, so the checker has it itself.
        let held = self.declarations.sum_payload(ty, true).ok()?;
        if of == Of::Option && name == "unwrap_or" && !held.owner() {
            return None;
        }
        let templates = &self.declarations.templates;
        let unit = *templates.members.get(&of)?;
        let key = (unit, name.to_owned(), arity + 1);
        templates.functions.contains_key(&key).then_some((of, unit))
    }
    pub(super) fn receiver_use(&self, scope: &Scope, receiver: &Expr, ty: Ty) -> Receiver {
        let place = match receiver {
            Expr::Name(name) => scope.contains_key(name),
            Expr::Member(..) | Expr::Index(..) => true,
            _ => false,
        };
        match (place, self.declarations.copy_sum(ty)) {
            (false, _) => Receiver::Given,
            (true, false) => Receiver::Taken,
            (true, true) => Receiver::Copied,
        }
    }
}
