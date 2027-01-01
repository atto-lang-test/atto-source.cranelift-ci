//! A named loan (`val v = borrow! c;` or `let v <- c;`) ends after its last
//! use, not at the end of its block.
//!
//! Before each statement the checker ends every named loan that no path from
//! there still needs. A path follows `break`, `continue`, `return` and failures
//! to where they lead. Naming a variable counts as a use, so a loan can only
//! last too long, never too short; a name cannot be declared twice in a scope.
use super::*;

/// The loans needed at each place that control can go to from a block.
#[derive(Clone, Default)]
pub(super) struct Needs {
    /// The code after the block.
    after: BTreeSet<String>,
    breaks: BTreeSet<String>,
    continues: BTreeSet<String>,
    /// Cleanups that run when the function returns.
    returns: BTreeSet<String>,
    /// The handler of a failure, and cleanups that run on the way to it.
    fails: BTreeSet<String>,
    /// For the body of a loop: names that no round uses before it sets them,
    /// and that the code after the loop does not use either.
    set_first: BTreeSet<String>,
}
impl Needs {
    /// All of these are needed wherever control goes.
    fn everywhere(names: BTreeSet<String>) -> Self {
        Self {
            after: names.clone(),
            breaks: names.clone(),
            continues: names.clone(),
            returns: names.clone(),
            fails: names,
            set_first: BTreeSet::new(),
        }
    }
    fn of(&self, name: &str) -> Ways {
        Ways {
            after: self.after.contains(name),
            breaks: self.breaks.contains(name),
            continues: self.continues.contains(name),
            returns: self.returns.contains(name),
            fails: self.fails.contains(name),
        }
    }
    fn set(&mut self, name: &str, ways: Ways) {
        for (names, needed) in [
            (&mut self.after, ways.after),
            (&mut self.breaks, ways.breaks),
            (&mut self.continues, ways.continues),
            (&mut self.returns, ways.returns),
            (&mut self.fails, ways.fails),
        ] {
            if needed {
                names.insert(name.to_owned());
            }
        }
    }
}
/// The same for one name.
#[derive(Clone, Copy)]
struct Ways {
    after: bool,
    breaks: bool,
    continues: bool,
    returns: bool,
    fails: bool,
}
impl Ways {
    fn any(self) -> bool {
        self.after || self.breaks || self.continues || self.returns || self.fails
    }
    /// The ways out of code that `cleanup` follows on every exit.
    fn through(self, cleanup: bool) -> Self {
        Self {
            after: self.after || cleanup,
            breaks: self.breaks || cleanup,
            continues: self.continues || cleanup,
            returns: self.returns || cleanup,
            fails: self.fails || cleanup,
        }
    }
}

/// Whether some path from the start of `body` needs the value of `name`.
fn needed(body: &[Stmt], name: &str, ways: Ways) -> bool {
    match scan(body, name, ways) {
        Scan::Needed => true,
        Scan::Ends(falls) => falls && ways.after,
    }
}
enum Scan {
    Needed,
    /// Not needed in the code itself. True if its end can be reached with the
    /// value still in place.
    Ends(bool),
}
fn scan(body: &[Stmt], name: &str, ways: Ways) -> Scan {
    for statement in body {
        match scan_statement(statement, name, ways) {
            Scan::Ends(true) => {}
            other => return other,
        }
    }
    Scan::Ends(true)
}
fn scan_arms<'a>(arms: impl Iterator<Item = &'a [Stmt]>, name: &str, ways: Ways) -> Scan {
    let mut falls = false;
    for arm in arms {
        match scan(arm, name, ways) {
            Scan::Needed => return Scan::Needed,
            Scan::Ends(ends) => falls |= ends,
        }
    }
    Scan::Ends(falls)
}
fn scan_statement(statement: &Stmt, name: &str, ways: Ways) -> Scan {
    let uses = |value: &Expr| names(value, name);
    let when = |needed: bool, falls: bool| match needed {
        true => Scan::Needed,
        false => Scan::Ends(falls),
    };
    // Any statement may fail.
    if ways.fails {
        return Scan::Needed;
    }
    match statement {
        // A new value or loan replaces the old one, once the right side is done.
        Stmt::Set(Expr::Name(target), value) if target == name => when(uses(value), false),
        Stmt::Let(_, _, value, _)
        | Stmt::TupleLet(_, value, _)
        | Stmt::InitField(_, value)
        | Stmt::Eval(value) => when(uses(value), true),
        Stmt::Set(place, value) | Stmt::WriteChannel(place, value) => {
            when(uses(place) || uses(value), true)
        }
        Stmt::Cooperate | Stmt::Cover(_) => Scan::Ends(true),
        Stmt::Break => when(ways.breaks, false),
        Stmt::Continue => when(ways.continues, false),
        Stmt::Return(value) => when(ways.returns || value.as_ref().is_some_and(uses), false),
        // `ways.fails` is false here, so nothing catches these.
        Stmt::Panic(value) | Stmt::Throw(value) | Stmt::Raise(value) => {
            when(uses(value) || ways.returns, false)
        }
        Stmt::If(condition, yes, no) => {
            if uses(condition) {
                return Scan::Needed;
            }
            scan_arms([yes.as_slice(), no].into_iter(), name, ways)
        }
        Stmt::ActorMatch(subject, arms) => {
            if uses(subject) {
                return Scan::Needed;
            }
            scan_arms(arms.iter().map(|arm| arm.2.as_slice()), name, ways)
        }
        Stmt::TryWriteMatch(subject, arms) => {
            if uses(subject) {
                return Scan::Needed;
            }
            scan_arms(arms.iter().map(|arm| arm.2.as_slice()), name, ways)
        }
        Stmt::EnumMatch(subject, arms) => {
            if uses(subject) || arms.iter().filter_map(|arm| arm.0.guard()).any(uses) {
                return Scan::Needed;
            }
            scan_arms(arms.iter().map(|arm| arm.1.as_slice()), name, ways)
        }
        // A later round needs nothing that the first one did not need already.
        Stmt::Loop(body) => round(body, name, ways),
        Stmt::For(init, condition, step, body) => {
            let fixed = scan_statement(init, name, ways);
            if matches!(fixed, Scan::Needed) || uses(condition) || body_names(step, name) {
                return Scan::Needed;
            }
            round(body, name, ways)
        }
        Stmt::ForEach(_, _, values, body) => {
            if uses(values) {
                return Scan::Needed;
            }
            round(body, name, ways)
        }
        Stmt::Try(body, _, catch) => {
            // The body may fail at its start, with the value still in place.
            scan_arms([catch.as_slice(), body].into_iter(), name, ways)
        }
        Stmt::Protect(body, cleanup) => {
            if cleanup_needs(cleanup, name, ways) {
                return Scan::Needed;
            }
            // What follows the cleanup follows the exits of the body.
            scan(body, name, ways)
        }
        // Its tasks run until the end of the scope.
        Stmt::TaskScope(body) => when(body_names(body, name), true),
    }
}
/// A loop whose body is `body`. The code after it can be reached.
fn round(body: &[Stmt], name: &str, ways: Ways) -> Scan {
    let inner = Ways {
        after: false,
        breaks: false,
        continues: false,
        ..ways
    };
    match scan(body, name, inner) {
        Scan::Needed => Scan::Needed,
        Scan::Ends(_) => Scan::Ends(true),
    }
}
/// Whether the cleanup itself uses the value. It runs on every exit.
fn cleanup_needs(cleanup: &Cleanup, name: &str, ways: Ways) -> bool {
    cleanup
        .captures
        .iter()
        .any(|(_, _, value)| names(value, name))
        || matches!(scan(&cleanup.body, name, ways), Scan::Needed)
}

/// Whether `value` names `name`, also inside code nested in it.
fn names(value: &Expr, name: &str) -> bool {
    let inside = |value: &Expr| names(value, name);
    match value {
        Expr::Name(other) | Expr::IsError(other, _) | Expr::Caught(other, _) => other == name,
        Expr::Int(_)
        | Expr::Double(_)
        | Expr::Bool(_)
        | Expr::Text(_)
        | Expr::Sleep(_)
        | Expr::Symbol(_)
        | Expr::Type(_) => false,
        Expr::Member(value, _)
        | Expr::Generic(value, _)
        | Expr::Prefix(_, value)
        | Expr::Lambda(_, _, value)
        | Expr::NamedArg(_, value)
        | Expr::SelectPlan(value)
        | Expr::ChannelNew(_, value)
        | Expr::PipeBuffer(_, value)
        | Expr::Early(value)
        | Expr::Cover(_, value) => inside(value),
        Expr::Index(left, right)
        | Expr::Binary(_, left, right)
        | Expr::TryChannelWrite(left, right) => inside(left) || inside(right),
        Expr::Call(callee, values) => inside(callee) || values.iter().any(inside),
        Expr::New(_, values) | Expr::Spawn(_, values, _, _) | Expr::List(values) => {
            values.iter().any(inside)
        }
        Expr::Choose(condition, yes, no) => inside(condition) || inside(yes) || inside(no),
        Expr::StateGuard(_, _, body, value) => {
            body_names(body, name) || value.as_deref().is_some_and(inside)
        }
        Expr::Task(_, body) => body_names(body, name),
        Expr::Function(lambda) => body_names(&lambda.body, name),
        Expr::SelectStatic(_, arms) => arms
            .iter()
            .any(|arm| inside(&arm.endpoint) || inside(&arm.arm)),
        Expr::Variant(value, fields) => {
            inside(value) || fields.iter().any(|(_, value)| inside(value))
        }
        Expr::Match(_, subject, arms) => {
            inside(subject)
                || arms
                    .iter()
                    .any(|(pattern, value)| pattern.guard().is_some_and(inside) || inside(value))
        }
    }
}
/// Whether any statement of `body` names `name`.
fn body_names(body: &[Stmt], name: &str) -> bool {
    body.iter()
        .any(|statement| statement_names(statement, name))
}
fn statement_names(statement: &Stmt, name: &str) -> bool {
    let inside = |value: &Expr| names(value, name);
    let body_inside = |body: &[Stmt]| body_names(body, name);
    match statement {
        Stmt::Let(_, _, value, _)
        | Stmt::TupleLet(_, value, _)
        | Stmt::InitField(_, value)
        | Stmt::Panic(value)
        | Stmt::Throw(value)
        | Stmt::Raise(value)
        | Stmt::Eval(value) => inside(value),
        Stmt::Set(place, value) | Stmt::WriteChannel(place, value) => {
            inside(place) || inside(value)
        }
        Stmt::For(init, condition, step, body) => {
            statement_names(init, name)
                || inside(condition)
                || body_inside(step)
                || body_inside(body)
        }
        Stmt::ForEach(_, _, values, body) => inside(values) || body_inside(body),
        Stmt::Loop(body) | Stmt::TaskScope(body) => body_inside(body),
        Stmt::Break | Stmt::Continue | Stmt::Cooperate | Stmt::Cover(_) => false,
        Stmt::Protect(body, cleanup) => {
            body_inside(body)
                || body_inside(&cleanup.body)
                || cleanup.captures.iter().any(|(_, _, value)| inside(value))
        }
        Stmt::ActorMatch(subject, arms) => {
            inside(subject) || arms.iter().any(|arm| body_inside(&arm.2))
        }
        Stmt::TryWriteMatch(subject, arms) => {
            inside(subject) || arms.iter().any(|arm| body_inside(&arm.2))
        }
        Stmt::EnumMatch(subject, arms) => {
            inside(subject)
                || arms
                    .iter()
                    .any(|(pattern, body)| pattern.guard().is_some_and(inside) || body_inside(body))
        }
        Stmt::Try(body, _, catch) => body_inside(body) || body_inside(catch),
        Stmt::Return(value) => value.as_ref().is_some_and(inside),
        Stmt::If(condition, yes, no) => inside(condition) || body_inside(yes) || body_inside(no),
    }
}

impl Binding {
    fn open_loan(&self) -> bool {
        self.named_loan && !self.loan_ended && !self.loan_expired
    }
    fn borrows_from(&self, index: usize) -> bool {
        self.index != index && self.borrows(index)
    }
}
impl Checker<'_> {
    /// End the named loans that nothing in `rest`, the code from here to the end
    /// of the block, or after it still needs.
    pub(super) fn end_unused_loans(&self, scope: &mut Scope, rest: &[Stmt]) {
        Self::end_loans_unless(scope, |name, _| needed(rest, name, self.needs.of(name)));
    }
    /// At the end of a block. A name declared in the block may outlive it: the
    /// first part of a `for` is a block of one statement.
    pub(super) fn end_unused_loans_after(&self, scope: &mut Scope, block_start: usize) {
        Self::end_loans_unless(scope, |name, binding| {
            // The handler of a `try` starts from the state at the end of its
            // body as well, so a loan that it needs stays open there.
            binding.index >= block_start
                || self.needs.after.contains(name)
                || self.needs.fails.contains(name)
        });
    }
    fn end_loans_unless(scope: &mut Scope, needed: impl Fn(&str, &Binding) -> bool) {
        let mut unused = scope
            .iter()
            .filter(|(name, binding)| binding.open_loan() && !needed(name, binding))
            .map(|(name, binding)| (name.clone(), binding.index))
            .collect::<Vec<_>>();
        // A local with several lenders lends under its own number. It keeps its
        // loans while another local borrows from it.
        while let Some(at) = unused
            .iter()
            .position(|(_, index)| !scope.values().any(|other| other.borrows_from(*index)))
        {
            let (name, _) = unused.swap_remove(at);
            let binding = scope.get_mut(&name).expect("named loan");
            binding.end_loans();
            binding.loan_ended = true;
        }
    }
    /// Before the first statement of `from` is checked.
    pub(super) fn enter_statement(&mut self, scope: &Scope, from: &[Stmt]) {
        let (statement, rest) = from.split_first().expect("a statement");
        let (arms, nested) = self.needs_inside(scope, statement, rest);
        self.handler_needs = self.needs_of_handler(scope, statement, rest);
        self.arm_needs = arms;
        self.needs = nested;
    }
    /// The names that hold a loan, or that a block of `statement` may set to one.
    fn may_lend<'s>(scope: &'s Scope, statement: &'s Stmt) -> impl Iterator<Item = &'s String> {
        let blocks = !matches!(
            statement,
            Stmt::Let(..) | Stmt::Set(..) | Stmt::Eval(..) | Stmt::Return(..)
        );
        scope
            .iter()
            .filter(move |(name, binding)| {
                binding.open_loan()
                    || blocks
                        && binding.flavor.rebinds()
                        && binding.ty.owner()
                        && statement_names(statement, name)
            })
            .map(|(name, _)| name)
    }
    /// At the end of a loop: whether each round sets `name` before it uses it.
    pub(super) fn set_in_each_round(&self, name: &str) -> bool {
        self.arm_needs.set_first.contains(name)
    }
    /// What is needed around `statement`: first for the blocks that are its
    /// arms or body, then for code nested in its expressions.
    fn needs_inside(&self, scope: &Scope, statement: &Stmt, rest: &[Stmt]) -> (Needs, Needs) {
        let (mut arms, mut held) = (Needs::default(), BTreeSet::new());
        for name in Self::may_lend(scope, statement) {
            let outer = self.needs.of(name);
            let after = needed(rest, name, outer);
            let named = statement_names(statement, name);
            if named || after || outer.any() {
                held.insert(name.clone());
            }
            let ways = Ways { after, ..outer };
            // A name that the loop itself needs is needed in every round.
            let in_loop = |again: bool| {
                let again = again || matches!(scan_statement(statement, name, ways), Scan::Needed);
                Ways {
                    after: again || after,
                    breaks: after,
                    continues: again || after,
                    ..ways
                }
            };
            let inner = match statement {
                Stmt::Loop(_) | Stmt::ForEach(..) => in_loop(false),
                Stmt::For(_, condition, step, _) => {
                    in_loop(names(condition, name) || body_names(step, name))
                }
                Stmt::Try(_, _, catch) => Ways {
                    fails: needed(catch, name, ways) || ways.fails,
                    ..ways
                },
                Stmt::Protect(_, cleanup) => ways.through(cleanup_needs(cleanup, name, ways)),
                Stmt::TaskScope(_) => ways.through(named || after),
                _ => ways,
            };
            arms.set(name, inner);
            let repeats = matches!(statement, Stmt::Loop(_) | Stmt::ForEach(..) | Stmt::For(..));
            if repeats && !inner.continues {
                arms.set_first.insert(name.clone());
            }
        }
        (arms, Needs::everywhere(held))
    }
    /// The handler of a `try`, or a cleanup: what its own exits lead to.
    fn needs_of_handler(&self, scope: &Scope, statement: &Stmt, rest: &[Stmt]) -> Needs {
        let mut result = Needs::default();
        for name in Self::may_lend(scope, statement) {
            let outer = self.needs.of(name);
            let ways = Ways {
                after: needed(rest, name, outer),
                ..outer
            };
            result.set(
                name,
                match statement {
                    // Control goes on to wherever the exit led.
                    Stmt::Protect(..) => Ways {
                        after: ways.any(),
                        ..ways
                    },
                    _ => ways,
                },
            );
        }
        result
    }
    /// Check a block that is an arm or the body of the current statement.
    pub(super) fn arm(
        &mut self,
        scope: &mut Scope,
        body: &[Stmt],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let needs = self.arm_needs.clone();
        self.block(scope, body, needs)
    }
    /// The same for a handler or cleanup.
    pub(super) fn handler(
        &mut self,
        scope: &mut Scope,
        body: &[Stmt],
    ) -> Result<(Vec<Instruction>, bool), String> {
        let needs = self.handler_needs.clone();
        self.block(scope, body, needs)
    }
    fn block(
        &mut self,
        scope: &mut Scope,
        body: &[Stmt],
        needs: Needs,
    ) -> Result<(Vec<Instruction>, bool), String> {
        let outer = std::mem::replace(&mut self.needs, needs);
        let checked = self.statements(scope, body);
        self.needs = outer;
        checked
    }
    /// Keep every loan that `body` names until the next call. For code that is
    /// checked one statement at a time.
    pub(super) fn keep_loans_of(&mut self, scope: &Scope, body: &[Stmt]) {
        let kept = scope
            .keys()
            .filter(|name| body_names(body, name))
            .cloned()
            .collect();
        self.needs = Needs::everywhere(kept);
    }
}
