# Index facts of nominal programs (v1)

`orescranelift --index-nominal-facts-v1 SOURCE.atto UNIT` prints the
[atto-index facts-v1](https://github.com/atto-lang/atto-index.rs/blob/main/docs/FACTS_V1.md)
of one source file: classes, enums, `Option`, `Result`, arrays, text, loops,
`guard` and `match`. The ordinary checker must accept the program first. No code
is generated.

| Record | Content |
| --- | --- |
| `function` | name, arity, owner, result type and position |
| `binding` | parameters, and `self` in constructors and methods |
| `guard` | each condition, its text, the guard around it and the earlier arms it rules out |
| `site` | each statement, with the innermost guard around it |

The keys and positions are those of atto-source.rs, and the ones that
[coverage objects](coverage-object-v1.md) count. So the statements and arms of a
coverage map can be looked up in the index.

Every function is `partial`. Its `gaps` say what is missing: calls, local
bindings and references, and the names that a guard reads. The arms of a `match`
are guarded by its subject only.

Programs that coverage refuses are refused here too, with
`E_INDEX_UNSUPPORTED`. `--index-facts-v1` is unchanged: it covers closed `int` and
`bool` programs, with calls but without positions.
