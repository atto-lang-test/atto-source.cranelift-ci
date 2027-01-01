# Coverage objects (v1)

`orescranelift emit-coverage-object-v1 SOURCE.atto UNIT MAP.json > OBJECT`
compiles the closed scalar profile to the same native object as `emit-object`,
plus one counter per hook of
[atto.tool-hooks.v1](https://github.com/atto-lang/atto-common-source/blob/main/docs/TOOL_HOOKS_V1.md).
The counters are compiled in ahead of time; no JIT is involved.

| Hook | Site key |
| --- | --- |
| function entry | `<name>/<arity>` |
| statement | `<fn>/site/<n>` |
| `if` or `else` arm | `<fn>/g<n>` |
| missing `else` | `<fn>/coverage/<n>` |

`MAP.json` is an atto-coverage v1 map. Its sites are sorted by key, and site `i`
is counted by element `i` of the exported array `int64_t atto_cov_counters_v1[]`.
The compiler never overwrites an existing map. The scalar parser keeps no
positions, so every site is at line 0, column 0, which means "unknown".

- Counters are updated atomically and stop at 4,294,967,295. Threads that reach
  the limit together can pass it by at most one each. They never wrap.
- Hits before a checked failure are kept, and the failure status is unchanged.
- Paths that share the code after an `if` share its counters, even though the
  compiler emits that code more than once.
- Each build checks that removing the probes gives back the plain program.
- `emit-object` output does not change.

Imports, `try`, `match`, conditional returns, tuples, structs, text and actors
fail with `E_COVERAGE_UNSUPPORTED`, and nothing is written.

## Nominal programs

`orescranelift emit-coverage-nominal-object-v1 SOURCE.atto UNIT MAP.json > OBJECT`
does the same for `emit-hosted-nominal-object-v1`: one file with classes, actors,
enums, `Option`, `Result`, arrays, text, loops, `guard` and `match`. The entry
point is that of the ordinary object, and the counters, their limit and the map
are as above. The map target ends in `-nominal-object`.

- Methods are `<Class>.<name>/<arity>`; the arity leaves out `self`.
- An actor's handler is `<Actor>.receive/1`. Its members and the hooks `init`,
  `on_start` and `tear_down` are `<Actor>.<name>/<arity>`. All instances of an
  actor share the counters, and the hits of a turn that failed or was restarted
  stay.
- Sites have the line and column that atto-source.rs reports.
- The arms of a returned `match` are statements. Other `match` arms have no site
  of their own; the statements in them do.
- Each build also compiles the program without its counters and requires the
  bytes of the ordinary object.

These fail with `E_COVERAGE_UNSUPPORTED`: imports, modules and namespaces; tasks
and channels; `try`, `trap`, `defer` and `recover`; `match` inside a larger
expression; generic declarations; and `mtd` methods outside a class. The last two
have no agreed site key yet.

`orescranelift --instrument-capabilities` prints the capability manifest.
Coverage is level L1: the backend has no error or cleanup hooks, which L2 needs.
