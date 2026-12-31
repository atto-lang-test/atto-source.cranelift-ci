#!/usr/bin/env bash
# Native actor images from two compilers in one live LLVM actor runtime.
#
# Builds the same Counter versions with this compiler and with atto-source.llvm,
# then runs LLVM's own hot-deploy test host, unmodified, for every pairing of
# running image and upgrade: canary, promote, supervisor restart, rollback and
# derived state migration, in one process, under ASan and UBSan.
#
# Env:
#   ATTO_LLVM_ROOT   atto-source.llvm checkout (runtime and test host)
#   ATTOLANG_LLVMC   its built oreslang-llvmc
#   ATTOC_CRANELIFT  this repository's built orescranelift
#   CLANG            clang matching the LLVM of ATTOLANG_LLVMC
#   CC               sanitizing C compiler (default: clang; on macOS the system one)
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
llvm="${ATTO_LLVM_ROOT:?set ATTO_LLVM_ROOT to an atto-source.llvm checkout}"
llvmc="${ATTOLANG_LLVMC:?set ATTOLANG_LLVMC to its built oreslang-llvmc}"
cranelift="${ATTOC_CRANELIFT:-$root/target/debug/orescranelift}"
clang="${CLANG:-clang}"
sources="$root/tests/fixtures/native-actor-image"
rt="$llvm/src/main/cpp/oreslang/runtime"
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT

case "$(uname -s)" in
  Darwin) cc="${CC:-/usr/bin/clang}"
          so_flags=(-shared -undefined dynamic_lookup); host_flags=() ;;
  *)      cc="${CC:-clang}"
          so_flags=(-shared -Wl,-Bsymbolic -Wl,--unresolved-symbols=ignore-all)
          host_flags=(-rdynamic -ldl) ;;
esac
san=(-fsanitize=address,undefined -fno-omit-frame-pointer -fno-sanitize-recover=undefined)
runtime=(AttoActorDeployV1 ActorOwnedI64Heap NativeActorScheduler NativeOresVM NativeActorFuture
         SourceActorBootstrap NativeExecutionContextStore NativeContinuationStore
         NativeAwaitTraceBridge NativeLogicalTrace NativeActorLogicalFramesV1)

mkdir "$work/llvm" "$work/cranelift" "$work/rt"
versions=(counter-v1 counter-v2 counter-v3-unhealthy counter-v4-schema counter-v5-renamed)
for v in "${versions[@]}"; do
  "$llvmc" --target=host "$sources/$v.atto" >"$work/$v.ll"
  "$clang" -O2 -fPIC -Wno-override-module -c -x ir "$work/$v.ll" -o "$work/llvm/$v.o"
  "$cranelift" emit-native-actor-image-v1 "$sources/$v.atto" "$work/cranelift/$v.o"
done
# Only LLVM accepts a computed initializer, which both must refuse to migrate.
"$llvmc" --target=host "$llvm/tests/fixtures/atto-hot-deploy-receive/counter-v7-nonconstant.atto" >"$work/v7.ll"
"$clang" -O2 -fPIC -Wno-override-module -c -x ir "$work/v7.ll" -o "$work/v7.o"
"$cc" "${so_flags[@]}" "$work/v7.o" -o "$work/v7.module"
for compiler in llvm cranelift; do
  for v in "${versions[@]:1}"; do
    "$cc" "${so_flags[@]}" "$work/$compiler/$v.o" -o "$work/$compiler/$v.module"
  done
done

# Same source, same exported identity: compare the raw descriptor and table.
cat >"$work/words.c" <<'C'
#include <dlfcn.h>
#include <inttypes.h>
#include <stdio.h>
/* Stand-ins for the runtime an image imports. Nothing here runs image code. */
#define STUB(name) void name(void) {}
STUB(ores_actor_i64_heap_field_try_init) STUB(ores_actor_i64_heap_field_try_read)
STUB(ores_actor_i64_heap_field_try_write) STUB(oreslang_source_actor_frame_push)
STUB(oreslang_source_actor_frame_store_i64) STUB(oreslang_source_actor_frame_load_i64)
STUB(oreslang_source_actor_frame_pop) STUB(oreslang_source_actor_panic)
int main(int argc, char** argv) {
    void* image = argc == 2 ? dlopen(argv[1], RTLD_LAZY | RTLD_LOCAL) : NULL;
    const uint64_t* abi = image ? dlsym(image, "atto_actor_Counter_abi_v1") : NULL;
    const uint64_t* fields = image ? dlsym(image, "atto_actor_Counter_fields_v1") : NULL;
    if (!abi || !fields) { fprintf(stderr, "%s\n", dlerror()); return 1; }
    for (int i = 0; i < 8; ++i) printf("abi %d %" PRIx64 "\n", i, abi[i]);
    for (uint64_t i = 0; i <= fields[0] * 5; ++i) printf("field %" PRIu64 " %" PRIx64 "\n", i, fields[i]);
    return 0;
}
C
"$cc" "$work/words.c" ${host_flags[@]+"${host_flags[@]}"} -o "$work/words"
for v in "${versions[@]:1}"; do
  "$work/words" "$work/llvm/$v.module" >"$work/$v.llvm.words"
  "$work/words" "$work/cranelift/$v.module" >"$work/$v.cranelift.words"
  diff "$work/$v.llvm.words" "$work/$v.cranelift.words"
done
echo "NATIVE_ACTOR_IMAGE_IDENTITY_PASS versions=$((${#versions[@]} - 1))"

for f in "${runtime[@]}"; do
  "$cc" -O1 -g "${san[@]}" -std=c11 -pthread -DORESLANG_SOURCE_ACTOR_TESTING \
    -I "$llvm/src/main/cpp" -c "$rt/$f.c" -o "$work/rt/$f.o"
done
"$cc" -O1 -g "${san[@]}" -std=c11 -pthread -DORESLANG_SOURCE_ACTOR_TESTING -I "$llvm/src/main/cpp" \
  -c "$llvm/tests/atto_actor_hot_deploy_v1_test.c" -o "$work/rt/host.o"
for running in llvm cranelift; do
  "$cc" "${san[@]}" -pthread "$work/$running/counter-v1.o" "$work"/rt/*.o \
    ${host_flags[@]+"${host_flags[@]}"} -o "$work/host-$running"
  for upgrade in llvm cranelift; do
    m="$work/$upgrade"
    if ! ASAN_OPTIONS=halt_on_error=1 UBSAN_OPTIONS=halt_on_error=1 "$work/host-$running" \
        "$m/counter-v2.module" "$m/counter-v3-unhealthy.module" "$m/counter-v4-schema.module" \
        "$m/counter-v5-renamed.module" "$work/v7.module" \
        "$llvm/tests/fixtures/atto-hot-deploy/bucket-vectors-v1.txt" >"$work/out" 2>&1; then
      tail -40 "$work/out" >&2
      echo "FAIL running=$running upgrade=$upgrade" >&2; exit 1
    fi
    for marker in SCHEMA_GATE CANARY CANARY_PANIC PROMOTE SUPERVISOR_RESTART ROLLBACK \
                  SCHEMA_MIGRATION MIGRATION_FAILURE MIGRATION_BUDGET; do
      grep -q "^ATTO_DEPLOY_${marker}_PASS " "$work/out"
    done
    grep -q '^ATTO_ACTOR_HOT_DEPLOY_V1_PASS ' "$work/out"
    echo "NATIVE_ACTOR_IMAGE_HOT_SWAP_PASS running=$running upgrade=$upgrade"
  done
done
