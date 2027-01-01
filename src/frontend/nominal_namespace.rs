//! Files of one namespace are one scope: a name that a file does not declare
//! can be a top-level declaration of another file, without an import
//! (atto-spec 2026-12-31-same-namespace-access). Each lookup table gets a second
//! entry for such a name, so a lookup by file and name needs no other step.
use super::*;

impl RawUnit {
    /// Whether the file declares a class, interface, enum, actor or error `name`.
    pub(super) fn declares_type(&self, name: &str) -> bool {
        self.classes.iter().any(|class| class.name == name)
            || self.interfaces.iter().any(|other| other.name == name)
            || self.enums.iter().any(|other| other.export().0 == name)
            || self.actors.iter().any(|actor| actor.name == name)
            || self.errors.iter().any(|other| other.name() == name)
    }
    pub(super) fn publishes_type(&self, name: &str) -> bool {
        let class = self.classes.iter().any(|c| c.name == name && c.public);
        let interface = self.interfaces.iter().any(|i| i.name == name && i.public);
        let actor = self.actors.iter().any(|a| a.name == name && a.public);
        let failure = self.errors.iter().any(|e| e.name() == name && e.public());
        let item = self.enums.iter().any(|e| e.export() == (name, true));
        class || interface || actor || failure || item
    }
}

/// Whether `user` sees `name` of `owner` without an import. An import of the
/// same name is nearer. The entry of a program belongs to that program.
pub(super) fn sees(units: &[RawUnit], user: usize, owner: usize, name: &str) -> bool {
    user != owner
        && name != "main"
        && !name.starts_with('$')
        && units[owner].reach.shares(name, &units[user].reach)
        && !units[user].imports.contains_key(name)
}

/// The unit that declares the type written `name` in `user`; `user` itself when
/// no other file does.
pub(super) fn type_home(units: &[RawUnit], user: usize, name: &str) -> usize {
    if units[user].declares_type(name) {
        return user;
    }
    (0..units.len())
        .find(|owner| sees(units, user, *owner, name) && units[*owner].declares_type(name))
        .unwrap_or(user)
}

/// The names a file offers to its namespace, or none for a file with modules.
pub(crate) fn shared_names(source: &str) -> Result<Vec<String>, String> {
    let unit = Parser::new(source, &[])?.unit(false, true)?;
    if unit.module.is_some() || !unit.file_modules.is_empty() {
        return Ok(Vec::new());
    }
    let mut names: Vec<String> = unit.functions.into_iter().map(|f| f.name).collect();
    names.extend(unit.classes.into_iter().map(|class| class.name));
    names.extend(unit.interfaces.into_iter().map(|interface| interface.name));
    names.extend(unit.actors.into_iter().map(|actor| actor.name));
    names.extend(unit.errors.iter().map(|class| class.name().to_owned()));
    names.extend(unit.enums.iter().map(|item| item.export().0.to_owned()));
    names.extend(unit.aliases.into_iter().map(|(name, _)| name));
    names.retain(|name| name != "main" && !unit.reach.internal.contains(name));
    Ok(names)
}

impl Declarations {
    /// Call once every class, interface, actor and enum has its number.
    pub(super) fn share_types(&mut self) {
        let Self {
            units,
            lent,
            class_names,
            interface_names,
            actor_names,
            enum_names,
            ..
        } = self;
        for names in [class_names, interface_names, actor_names, enum_names] {
            share(units, lent, names);
        }
    }
    /// Call once every error class has its number.
    pub(super) fn share_errors(&mut self) {
        share(&self.units, &mut self.lent, &mut self.error_names);
    }
    /// Call once every function has its number.
    pub(super) fn share_functions(&mut self) {
        // `None` when two files have such a function with other parameter types.
        // Like in one file, a call cannot choose between those yet.
        let mut found: HashMap<(usize, String, usize), Option<usize>> = HashMap::new();
        for ((owner, name, arity), id) in &self.function_names {
            for user in 0..self.units.len() {
                let key = (user, name.clone(), *arity);
                if sees(&self.units, user, *owner, name) && !self.function_names.contains_key(&key)
                {
                    found
                        .entry(key)
                        .and_modify(|known| *known = None)
                        .or_insert(Some(*id));
                }
            }
        }
        for (key, id) in found {
            let Some(id) = id else { continue };
            if self.units[key.0].reach.module {
                self.lent.insert((key.0, key.1.clone(), Some(key.2)));
            }
            self.function_names.insert(key, id);
        }
    }
    /// Whether `unit` may use the declaration that `owner.name` finds; `arity`
    /// is for a function. A module does not pass on the names it only sees.
    pub(super) fn admits(
        &self,
        (owner, name, arity): (usize, &str, Option<usize>),
        unit: usize,
        public: bool,
    ) -> bool {
        owner == unit
            || !self.lent.contains(&(owner, name.to_owned(), arity))
                && (public
                    || self.units[owner]
                        .reach
                        .shares(name, &self.units[unit].reach))
    }
}

/// Gives every file that sees a type of `names` its own entry for it.
fn share(
    units: &[RawUnit],
    lent: &mut HashSet<(usize, String, Option<usize>)>,
    names: &mut HashMap<(usize, String), usize>,
) {
    let declared: Vec<_> = names.iter().map(|(key, id)| (key.clone(), *id)).collect();
    for ((owner, name), id) in declared {
        for user in 0..units.len() {
            if sees(units, user, owner, &name) && !units[user].declares_type(&name) {
                names.insert((user, name.clone()), id);
                if units[user].reach.module {
                    lent.insert((user, name.clone(), None));
                }
            }
        }
    }
}
