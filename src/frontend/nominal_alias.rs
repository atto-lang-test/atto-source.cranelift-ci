//! `type Name = T;`, also written `define type Name as T;`: a second name for a
//! type (atto-spec opaque-newtypes-bounds-const-generics-v1). Every use is
//! replaced before generic declarations are copied, so later passes never see
//! an alias. The other files of its namespace can use it too.
use super::*;
use generics::{Node, walk_unit};

impl Parser {
    /// The declaration after `type`.
    pub(super) fn type_alias(&mut self, equals: &str) -> Result<(String, TypeSyntax), String> {
        let name = self.name()?;
        if self.peek() == "<" {
            return Err(error(
                "E_GENERIC: a generic type alias is not supported yet",
            ));
        }
        self.need(equals)?;
        let ty = self.ty(0)?;
        self.need(";")?;
        Ok((name, ty))
    }
}

/// The aliases of every file, and where each file finds the ones it can use.
struct Aliases {
    /// By the unit that declares it, as written there.
    written: HashMap<(usize, String), TypeSyntax>,
    /// The same types in a form that means the same in every unit.
    placed: HashMap<(usize, String), TypeSyntax>,
    /// The unit that declares `name`, by the unit that uses it.
    homes: HashMap<(usize, String), usize>,
}

/// Replaces every use of a type alias by the type it stands for.
pub(super) fn expand(units: &mut [RawUnit]) -> Result<(), String> {
    let mut written = HashMap::new();
    for (index, unit) in units.iter_mut().enumerate() {
        for (name, ty) in std::mem::take(&mut unit.aliases) {
            let taken = unit.declares_type(&name) || generics::is_type_word(&name);
            if taken || written.contains_key(&(index, name.clone())) {
                return Err(error(format!("E_DUPLICATE: type {name}")));
            }
            written.insert((index, name), ty);
        }
    }
    if written.is_empty() {
        return Ok(());
    }
    let mut homes = HashMap::new();
    for (owner, name) in written.keys() {
        for user in 0..units.len() {
            let key = (user, name.clone());
            let other = units[user].declares_type(name) || written.contains_key(&key);
            if user == *owner || !other && namespace::sees(units, user, *owner, name) {
                homes.insert(key, *owner);
            }
        }
    }
    let mut placed = HashMap::new();
    for ((owner, name), ty) in &written {
        // Only another file needs this form.
        if (0..units.len()).any(|user| namespace::sees(units, user, *owner, name)) {
            let mut ty = ty.clone();
            place(&mut ty, units, &homes, *owner)?;
            placed.insert((*owner, name.clone()), ty);
        }
    }
    let aliases = Aliases {
        written,
        placed,
        homes,
    };
    // An alias that nothing uses must still name a type without a cycle.
    for ((unit, _), ty) in &aliases.written {
        aliases.replace(&mut ty.clone(), *unit, 0)?;
    }
    for (index, unit) in units.iter_mut().enumerate() {
        for ty in &mut unit.stores {
            aliases.replace(ty, index, 0)?;
        }
        walk_unit(unit, &mut |node| match node {
            Node::Type(ty) => aliases.replace(ty, index, 0),
            _ => Ok(()),
        })?;
    }
    Ok(())
}

impl Aliases {
    fn replace(&self, ty: &mut TypeSyntax, unit: usize, depth: usize) -> Result<(), String> {
        let key = match ty.name.as_slice() {
            [name] => Some((unit, name.clone())),
            _ => generics::placed_name(&ty.name)?,
        };
        if let Some(key) = key
            && let Some(home) = self.homes.get(&key)
        {
            let name = key.1;
            if depth == self.written.len() {
                return Err(error(format!("E_TYPE: type {name} refers to itself")));
            }
            if !ty.args.is_empty() {
                return Err(error(format!("E_GENERIC: {name} takes no type arguments")));
            }
            let from = if *home == unit {
                &self.written
            } else {
                &self.placed
            };
            *ty = from
                .get(&(*home, name))
                .cloned()
                .ok_or_else(|| error("missing type alias"))?;
            return self.replace(ty, unit, depth + 1);
        }
        ty.args
            .iter_mut()
            .try_for_each(|ty| self.replace(ty, unit, depth))
    }
}

/// Rewrites a type written in `unit` so that it can be read in another file.
fn place(
    ty: &mut TypeSyntax,
    units: &[RawUnit],
    homes: &HashMap<(usize, String), usize>,
    unit: usize,
) -> Result<(), String> {
    for argument in &mut ty.args {
        place(argument, units, homes, unit)?;
    }
    let (owner, name) = match ty.name.as_slice() {
        [name] => {
            let declared = units[unit].declares_type(name)
                || namespace::type_home(units, unit, name) != unit
                || homes.contains_key(&(unit, name.clone()));
            if !declared {
                return Ok(());
            }
            (unit, name)
        }
        [module, name] => {
            let Some(owner) = units[unit].imports.get(module) else {
                return Ok(());
            };
            let other = &units[*owner];
            if other.provider.is_none()
                && !other.publishes_type(name)
                && !other.reach.shares(name, &units[unit].reach)
            {
                return Err(error(format!("private type {module}.{name}")));
            }
            (*owner, name)
        }
        _ => return Ok(()),
    };
    ty.name = generics::placed(owner, name.clone()).name;
    Ok(())
}
