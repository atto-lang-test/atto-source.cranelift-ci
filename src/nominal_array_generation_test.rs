//! Array handles must stay valid once a server has opened more than 2^32
//! requests. These tests link and run the emitted objects against a small
//! model of the record and array region ABI.
use super::*;
use std::process::Command;

/// Keeps each value it is given and rejects any handle it did not issue.
const REGIONS: &str = "#include <stdint.h>
#include <stdlib.h>
static struct { int64_t live, size, at[16]; } arrays[262144];
static int64_t tokens, records[65536][8], record_count, open_regions;
int32_t oreslang_int_array_try_region_open(int64_t* out) { ++open_regions; *out = 7; return 0; }
void oreslang_int_array_region_close(int64_t region) { if (region != 7) abort(); --open_regions; }
int32_t oreslang_int_array_try_new(int64_t region, int64_t* out) {
    if (region != 7 || tokens == 262143) return 1;
    *out = ++tokens; arrays[tokens].live = 1; return 0;
}
static int owned(int64_t region, int64_t token) {
    return region == 7 && token > 0 && token <= tokens && arrays[token].live;
}
int32_t oreslang_int_array_try_add(int64_t region, int64_t token, int64_t value) {
    if (!owned(region, token) || arrays[token].size == 16) return 1;
    arrays[token].at[arrays[token].size++] = value; return 0;
}
int64_t oreslang_int_array_length(int64_t region, int64_t token) {
    if (!owned(region, token)) abort();
    return arrays[token].size;
}
int32_t oreslang_int_array_try_get_copy(int64_t region, int64_t token, int64_t index, int64_t* out) {
    if (!owned(region, token) || index < 0 || index >= arrays[token].size) return 0;
    *out = arrays[token].at[index]; return 1;
}
void oreslang_int_array_drop(int64_t region, int64_t token) {
    if (!owned(region, token)) abort();
    arrays[token].live = 0;
}
int64_t ores_record_region_begin(void) { return 0; }
int64_t ores_record_region_end(void) { return 0; }
int64_t ores_record_new(int64_t schema, int64_t fields, const int64_t* values) {
    if (record_count == 65535 || fields > 7) return 0;
    ++record_count; records[record_count][7] = schema;
    for (int64_t i = 0; i < fields; ++i) records[record_count][i] = values[i];
    return record_count;
}
int64_t ores_record_new_mutable(int64_t schema, int64_t fields, const int64_t* values, uint64_t mask) {
    (void)mask; return ores_record_new(schema, fields, values);
}
int64_t ores_record_check(int64_t handle, int64_t schema) {
    return handle > 0 && handle <= record_count && records[handle][7] == schema ? 0 : 1;
}
int64_t ores_record_check_shape(int64_t handle, int64_t schema, int64_t fields) {
    (void)fields; return ores_record_check(handle, schema);
}
int64_t ores_record_get(int64_t handle, int64_t schema, int64_t field) {
    if (ores_record_check(handle, schema)) abort();
    return records[handle][field];
}
int64_t ores_record_set(int64_t handle, int64_t schema, int64_t field, int64_t value) {
    if (ores_record_check(handle, schema)) abort();
    records[handle][field] = value; return 0;
}
/* The text of an error is never read here. */
int64_t ores_string_region_begin(int64_t bytes) { (void)bytes; return 0; }
int64_t ores_string_region_end(void) { return 0; }
int32_t ores_string_region_is_healthy(void) { return 1; }
int64_t ores_string_literal(const char* at, int64_t size) { (void)at; (void)size; return 1; }
#define UNUSED(name) int64_t name(void) { abort(); }
UNUSED(ores_string_concat) UNUSED(ores_string_contains_literal) UNUSED(ores_string_equal)
UNUSED(ores_string_from_bool) UNUSED(ores_string_from_i64) UNUSED(ores_string_replace_literal)
UNUSED(ores_string_scalar_length) UNUSED(ores_string_starts_with)
extern int32_t oreslang_nominal_entry_v1(int64_t*);
int main(void) {
    int64_t value = -1;
    int32_t status = oreslang_nominal_entry_v1(&value);
    return status || open_regions ? 99 : (int)value;
}
";

const SCRATCH_HOST: &str = "#include <stdint.h>
#include <string.h>
extern int32_t begin_probe(int64_t*);
static int admitted(int64_t generation) {
    int64_t context[8192];
    memset(context, 0, sizeof context);
    context[GENERATION] = generation;
    int32_t opened = begin_probe(context);
    return opened && context[GENERATION] == generation + 1 && context[ACTIVE] == 1;
}
int main(void) {
    const int64_t limit = (INT64_C(1) << 46) - 1;
    if (!admitted(1)) return 1;
    if (!admitted(INT32_MAX - INT64_C(1)) || !admitted(INT32_MAX)) return 2;
    if (!admitted(UINT32_MAX) || !admitted(INT64_C(1) << 32)) return 3;
    if (!admitted(limit - 1)) return 4;
    if (admitted(limit) || admitted(INT64_MAX) || admitted(-1)) return 5;
    return 42;
}
";

/// Builds arrays, replaces an array field, and reads through every handle.
/// The replaced array's slot is cleared, so its token must not be dropped twice.
const GUEST: &str = "define class Pair as
  pub let Array<int> left;
  pub val mut Array<int> right;
end
pub fnc main(): int {
  val pair = new Pair(new Array<int>(), new Array<int>());
  val next = new Array<int>();
  next.add(40);
  next.add(2);
  set pair.left <- take! next;
  pair.right.add(5);
  return pair.left[0] + pair.left[1] + pair.right.size - 1;
}";

fn run(name: &str, object: &[u8], host: &str, defines: &[String]) -> i32 {
    let directory = std::env::temp_dir().join(format!(
        "atto-array-generation-{name}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let guest = directory.join("guest.o");
    let source = directory.join("host.c");
    let binary = directory.join("guest");
    std::fs::write(&guest, object).unwrap();
    std::fs::write(&source, host).unwrap();
    let built = Command::new("cc")
        .args(defines)
        .args([&source, &guest])
        .arg("-o")
        .arg(&binary)
        .status()
        .unwrap();
    assert!(built.success(), "{name}: link failed");
    let status = Command::new(&binary).status().unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    status.code().unwrap_or(-1)
}

#[test]
fn array_handles_work_past_the_32_bit_generation_range() {
    let program = crate::nominal_frontend::parse(GUEST, &[]).expect("checked array guest");
    for (name, generation) in [
        ("first", 1),
        ("i31", 1 << 31),
        ("u32", i64::from(u32::MAX)),
        ("past-u32", (1 << 32) + 1),
        ("last", ARRAY_GENERATION_LIMIT),
    ] {
        FIRST_ARRAY_GENERATION.set(generation);
        let object = emit(&program).expect("array guest object");
        FIRST_ARRAY_GENERATION.set(1);
        assert_eq!(
            run(name, &object, REGIONS, &[]),
            42,
            "generation {generation}"
        );
    }
}

#[test]
fn request_scratch_opens_past_the_32_bit_generation_range() {
    let mut module = object_module().unwrap();
    let probe = declare(&mut module, "begin_probe", Linkage::Export, 1, &[I32]).unwrap();
    let mut context = module.make_context();
    context.func.signature = module.make_signature();
    context.func.signature.params.push(AbiParam::new(I64));
    context.func.signature.returns.push(AbiParam::new(I32));
    let mut builder_context = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut context.func, &mut builder_context);
    let entry = builder.create_block();
    let fail = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    builder.switch_to_block(entry);
    builder.seal_block(entry);
    let arrays = builder.block_params(entry)[0];
    http_program::begin_array_scratch(&mut builder, arrays, fail);
    let opened = builder.ins().iconst(I32, 1);
    builder.ins().return_(&[opened]);
    builder.switch_to_block(fail);
    builder.seal_block(fail);
    let refused = builder.ins().iconst(I32, 0);
    builder.ins().return_(&[refused]);
    builder.finalize(module.target_config());
    module.define_function(probe, &mut context).unwrap();
    let object = module.finish().emit().unwrap();
    let defines = [
        format!("-DGENERATION={}", ARRAY_GENERATION / 8),
        format!("-DACTIVE={}", ARRAY_SCRATCH_ACTIVE / 8),
    ];
    assert_eq!(run("begin", &object, SCRATCH_HOST, &defines), 42);
}

/// Each `main` runs far more rounds than there are array slots.
const REUSE: &[(&str, &str)] = &[
    (
        "arrays a function only uses itself",
        "fnc size(int a): int {
  let mut Array<int> out = new Array<int>();
  out.add(a);
  return out.size;
}
pub fnc main(): int {
  let int total = 0;
  for (let int i = 0; i < 20000; set i <- i + 1) do set total <- total + size(i); done
  if total != 20000 do return 2; fi
  return 42;
}",
    ),
    (
        "arrays handed to the caller, then dropped",
        "fnc made(int a): Array<int> {
  let mut Array<int> out = new Array<int>();
  out.add(a);
  return take! out;
}
fnc last(int a): int {
  let bytes = made(a);
  if a < 0 do return -1; fi
  return bytes[0];
}
pub fnc main(): int {
  for (let int i = 0; i < 20000; set i <- i + 1) do
    if last(i) != i do return 2; fi
  done
  return 42;
}",
    ),
    (
        "loop rounds in one function, with continue and break",
        "fnc made(int a): Array<int> {
  let mut Array<int> out = new Array<int>();
  out.add(a);
  return take! out;
}
pub fnc main(): int {
  val keep = made(7);
  let int total = 0;
  for (let int i = 0; i < 20000; set i <- i + 1) do
    val bytes = made(i);
    if i < 10000 do continue; fi
    set total <- total + bytes.size;
  done
  if total != 10000 do return 2; fi
  let int n = 0;
  while true do
    val bytes = made(n);
    set n <- n + bytes.size;
    if n == 20000 do break; fi
  done
  if n != 20000 do return 3; fi
  let int seen = 0;
  while made(seen).size == 1 && seen < 20000 do set seen <- seen + 1; done
  if seen != 20000 || keep[0] != 7 do return 4; fi
  return 42;
}",
    ),
    (
        "an object whose array field a method replaces",
        "define class Text as
  let mut Array<int> bytes = new Array<int>();
  pub size() -> int { return self.bytes.size; }
  pub append(mut self)(int value) -> void {
    let mut Array<int> staged = new Array<int>();
    for (let int i = 0; i < self.bytes.size; set i <- i + 1) do staged.add(self.bytes[i]); done
    staged.add(value);
    set self.bytes <- take! staged;
  }
end
fnc build(int a): int {
  let mut text = new Text();
  text.append(a);
  text.append(a);
  return text.size();
}
pub fnc main(): int {
  for (let int i = 0; i < 10000; set i <- i + 1) do
    if build(i) != 2 do return 2; fi
  done
  return 42;
}",
    ),
];

/// Arrays that are still reachable after a call or a round, next to arrays that
/// are freed. A wrong free makes the later read fail.
const KEPT: &[(&str, &str)] = &[
    (
        "a field set through a borrowed parameter",
        "define class Box as
  pub let mut Array<int> items = new Array<int>();
end
fnc fill(borrow! mut Box box, int a): int {
  let mut Array<int> next = new Array<int>();
  next.add(a);
  set box.items <- take! next;
  return 0;
}
fnc through(borrow! mut Box box, int a): int { return fill(borrow! mut box, a); }
fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
pub fnc main(): int {
  let mut box = new Box();
  if through(borrow! mut box, 40) != 0 || noise(1) != 2 do return 2; fi
  for (let int i = 0; i < 3; set i <- i + 1) do
    val ignored = fill(borrow! mut box, 40 + i);
    if noise(i) != 2 do return 3; fi
  done
  if box.items[0] != 42 do return 4; fi
  return box.items[0];
}",
    ),
    (
        "a field of an older object, set in the loop",
        "define class Box as
  pub let mut Array<int> items = new Array<int>();
end
fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
pub fnc main(): int {
  let mut box = new Box();
  for (let int i = 0; i < 43; set i <- i + 1) do
    let mut Array<int> next = new Array<int>();
    next.add(i);
    set box.items <- take! next;
    if noise(i) != 2 do return 2; fi
  done
  return box.items[0];
}",
    ),
    (
        "an object with an array, added to an older array",
        "define class Box as
  pub let mut Array<int> items = new Array<int>();
end
fnc boxed(int a): Box {
  let mut box = new Box();
  box.items.add(a);
  return take! box;
}
fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
pub fnc main(): int {
  let mut Array<Box> boxes = new Array<Box>();
  for (let int i = 0; i < 10; set i <- i + 1) do
    let one = boxed(i);
    boxes.add(take! one);
    if noise(i) != 2 do return 2; fi
  done
  let int total = 0;
  for (let int i = 0; i < 10; set i <- i + 1) do set total <- total + boxes[i].items[0]; done
  if total != 45 do return 3; fi
  return 42;
}",
    ),
    (
        "a result that carries the array",
        "fnc found(int a): Option<Array<int>> {
  if a < 0 do return None; fi
  let mut Array<int> out = new Array<int>();
  out.add(a);
  return Some(take! out);
}
fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
pub fnc main(): int {
  let int total = 0;
  for (let int i = 0; i < 6000; set i <- i + 1) do
    val one = found(i).unwrap();
    if noise(i) != 2 || one[0] != i do return 2; fi
    set total <- total + one.size;
  done
  if total != 6000 do return 3; fi
  val last = found(42).unwrap();
  if noise(1) != 2 do return 4; fi
  return last[0];
}",
    ),
];

/// The same, with calls and rounds that end in an error or run a cleanup.
const REUSE_AFTER_ERRORS: &[(&str, &str)] = &[
    (
        "a function that throws, caught in a loop",
        "fnc odd(int a): int {
  let Array<int> x = [a, a];
  if Integer.rem(a, 2) == 1 do throw! new Error(\"odd\"); fi
  return x.size;
}
pub fnc main(): int {
  let int caught = 0;
  for (let int i = 0; i < 20000; set i <- i + 1) do
    try { if odd(i) != 2 do return 2; fi } catch (e) { set caught <- caught + 1; }
  done
  if caught != 10000 do return 3; fi
  return 42;
}",
    ),
    (
        "a function that throws, trapped in a loop",
        "fnc odd(int a): int {
  let Array<int> x = [a, a];
  if Integer.rem(a, 2) == 1 do throw! new Error(\"odd\"); fi
  return x.size;
}
pub fnc main(): int {
  let int total = 0;
  for (let int i = 0; i < 20000; set i <- i + 1) do
    val one = trap! odd(i);
    do match one over
      on Ok(v) -> { set total <- total + v; }
      on Err(e) -> { set total <- total + 1; }
    end
  done
  if total != 30000 do return 3; fi
  return 42;
}",
    ),
    (
        "cleanups that make arrays, on every way out of a round",
        "fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
fnc count(int a): int {
  let Array<int> x = [a];
  try {
    if Integer.rem(a, 3) == 0 do return x.size; fi
    if Integer.rem(a, 3) == 1 do throw! new Error(\"one\"); fi
  } catch (e) { return noise(a); } finally { val n = noise(a); }
  return 3;
}
pub fnc main(): int {
  let int total = 0;
  let int i = 0;
  loop {
    let Array<int> mine = [i];
    try {
      set i <- i + 1;
      if i == 18001 do break; fi
      if i > 9000 do continue; fi
      set total <- total + count(i) * mine.size;
    } finally { if noise(i) != 2 || mine[0] + 1 != i do return_wrong(); fi }
  }
  if total != 18000 do return 3; fi
  return 42;
}
fnc return_wrong(): void { panic! new Error(\"wrong\"); }",
    ),
];

/// Arrays that leave through a cleanup or after an error was caught.
const KEPT_AFTER_ERRORS: &[(&str, &str)] = &[
    (
        "an array returned while a cleanup makes others",
        "fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
fnc made(int a): Array<int> {
  let mut Array<int> out = new Array<int>();
  defer { val n = noise(0 - a); };
  out.add(a);
  return take! out;
}
fnc last(int a): int { val one = made(a); val n = noise(1); return one[0]; }
pub fnc main(): int {
  for (let int i = 0; i < 20000; set i <- i + 1) do
    if last(i) != i do return 2; fi
  done
  val kept = made(42);
  if noise(7) != 2 do return 3; fi
  return kept[0];
}",
    ),
    (
        "an array set in a cleanup, before the error goes on",
        "define class Box as
  pub let mut Array<int> items = new Array<int>();
end
fnc noise(int a): int { let Array<int> x = [a, a]; return x.size; }
fnc fill(borrow! mut Box box, int a): int {
  defer {
    let mut Array<int> next = new Array<int>();
    next.add(a);
    set box.items <- take! next;
  };
  throw! new Error(\"after\");
}
pub fnc main(): int {
  let mut box = new Box();
  for (let int i = 0; i < 43; set i <- i + 1) do
    try { val n = fill(borrow! mut box, i); return 2; } catch (e) { if noise(i) != 2 do return 3; fi }
    if noise(i) != 2 || box.items[0] != i do return 4; fi
  done
  return box.items[0];
}",
    ),
];

fn programs() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    let plain = REUSE.iter().chain(KEPT);
    plain.chain(REUSE_AFTER_ERRORS).chain(KEPT_AFTER_ERRORS)
}

#[test]
fn dropped_arrays_give_their_slots_back() {
    let mut wrong = Vec::new();
    for (index, (what, source)) in programs().enumerate() {
        let program = crate::nominal_frontend::parse(source, &[])
            .unwrap_or_else(|error| panic!("{what}: {error}"));
        let object = emit(&program).unwrap_or_else(|error| panic!("{what}: {error}"));
        let code = run(&format!("reuse-{index}"), &object, REGIONS, &[]);
        if code != 42 {
            wrong.push(format!("{what}: {code}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn functions_that_drop_their_arrays_free_them() {
    for (what, source) in programs() {
        let program = crate::nominal_frontend::parse(source, &[]).unwrap();
        let lifetimes = array_lifetime::ArrayLifetimes::new(&program);
        assert!(
            (0..program.functions.len()).any(|index| lifetimes.call_frees(&program, index)),
            "{what}: nothing is freed"
        );
    }
}
