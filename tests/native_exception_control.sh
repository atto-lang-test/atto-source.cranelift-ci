#!/usr/bin/env bash
# Runs the throw/raise/panic/cleanup programs on one native backend.
#   native_exception_control.sh cranelift|llvm COMPILER NATIVE_BUILDER [WORK_DIR]
# Each program states its own expectation: `// exit:` (a number, `nonzero` or
# `any`), one `// out:` per stdout line, `// err:` for text in stderr,
# `// signal:` for a signal sent after its first output, or `// reject:` for a
# diagnostic. A server in http/ prints its port, then answers one
# `// get: PATH STATUS BODY` after another.
# CARRIERS and JOBS override the defaults.
set -euo pipefail
export BACKEND=$1 COMPILER=$2 BUILDER=$3
WORK=${4:-$(mktemp -d)}
export WORK CARRIERS=${CARRIERS:-2}
export ATTO_RUNTIME_OBJECTS=${ATTO_RUNTIME_OBJECTS:-$WORK/runtime}
FIXTURES=$(cd "$(dirname "$0")" && pwd)/fixtures/exception-control-v1

compile() { # source, object
  if [ "$BACKEND" = cranelift ]; then
    "$COMPILER" emit-hosted-nominal-object-v1 "$1" >"$2"
  else
    "$COMPILER" --emit-nominal-llvm-v1 "$1" -o "$2.ll" &&
      "${CLANG:-clang}" -Wno-override-module "${OPT:--O2}" -c "$2.ll" -o "$2"
  fi
}
check() {
  local source=$1 name dir want got code signal pid
  name=$(basename "$(dirname "$source")")/$(basename "$source" .atto)
  dir=$WORK/$name; mkdir -p "$dir"
  want=$(sed -n 's|^// reject: ||p' "$source")
  if [ -n "$want" ]; then
    if compile "$source" "$dir/guest.o" 2>"$dir/diagnostic" >"$dir/stdout"; then
      echo "FAIL $name: accepted"; return 1
    fi
    cat "$dir/stdout" >>"$dir/diagnostic"
    grep -qF "$want" "$dir/diagnostic" || { echo "FAIL $name: $(tail -1 "$dir/diagnostic")"; return 1; }
    echo "ok   $name"; return 0
  fi
  compile "$source" "$dir/guest.o" >"$dir/diagnostic" 2>&1 ||
    { echo "FAIL $name: $(tail -1 "$dir/diagnostic")"; return 1; }
  bash "$BUILDER" "$dir/guest.o" "$dir/bin" >"$dir/link" 2>&1 ||
    { echo "FAIL $name: link, see $dir/link"; return 1; }
  code=0
  signal=$(sed -n 's|^// signal: ||p' "$source")
  : >"$dir/stdout"
  # In the foreground, so that timeout passes a signal on only once.
  timeout --foreground 60 "$dir/bin/native-cli" --carriers "$CARRIERS" -- >"$dir/stdout" 2>"$dir/stderr" </dev/null &
  pid=$!
  if [ -n "$signal" ]; then
    for _ in $(seq 300); do [ -s "$dir/stdout" ] && break; sleep 0.1; done
    kill "-$signal" "$pid"
  fi
  wait "$pid" || code=$?
  sed -n 's|^// out: ||p' "$source" >"$dir/expected"
  if ! cmp -s "$dir/expected" "$dir/stdout"; then
    echo "FAIL $name: output"; diff "$dir/expected" "$dir/stdout" || true; tail -2 "$dir/stderr"; return 1
  fi
  want=$(sed -n 's|^// err: ||p' "$source")
  if [ -n "$want" ] && ! grep -qF "$want" "$dir/stderr"; then
    echo "FAIL $name: stderr"; tail -2 "$dir/stderr"; return 1
  fi
  want=$(sed -n 's|^// exit: ||p' "$source")
  case $want in
    any) got=1 ;;
    nonzero) got=$((code != 0 && code < 124)) ;;
    *) got=$((code == want)) ;;
  esac
  [ "$got" = 1 ] || { echo "FAIL $name: exit $code, expected $want"; tail -2 "$dir/stderr"; return 1; }
  echo "ok   $name"
}
serve() {
  local source=$1 name dir pid port path status body code=0
  name=http/$(basename "$source" .atto)
  dir=$WORK/$name; mkdir -p "$dir"
  compile "$source" "$dir/guest.o" >"$dir/diagnostic" 2>&1 ||
    { echo "FAIL $name: $(tail -1 "$dir/diagnostic")"; return 1; }
  bash "$(dirname "$BUILDER")/build-native-source-http.sh" "$dir/guest.o" "$dir/bin" >"$dir/link" 2>&1 ||
    { echo "FAIL $name: link, see $dir/link"; return 1; }
  : >"$dir/stdout"
  timeout 60 "$dir/bin/native-http-server" 0 16 "$CARRIERS" >"$dir/stdout" 2>"$dir/stderr" </dev/null &
  pid=$!
  for _ in $(seq 300); do [ -s "$dir/stdout" ] && break; sleep 0.1; done
  port=$(head -1 "$dir/stdout")
  while read -r path status body; do
    printf '%s %s\n' "$status" "$body" >"$dir/want"
    curl -s -m 10 -w '\n%{http_code}' "http://127.0.0.1:$port$path" >"$dir/reply" || true
    echo "$(tail -1 "$dir/reply") $(head -1 "$dir/reply")" >"$dir/got"
    cmp -s "$dir/want" "$dir/got" ||
      { echo "FAIL $name $path: $(cat "$dir/got")"; kill "$pid"; return 1; }
  done < <(sed -n 's|^// get: ||p' "$source")
  wait "$pid" || code=$?
  sed -n 's|^// out: ||p' "$source" >"$dir/expected"
  if ! tail -n +2 "$dir/stdout" | cmp -s "$dir/expected" -; then
    echo "FAIL $name: output"; cat "$dir/stdout"; return 1
  fi
  [ "$code" = "$(sed -n 's|^// exit: ||p' "$source")" ] || { echo "FAIL $name: exit $code"; tail -2 "$dir/stderr"; return 1; }
  echo "ok   $name"
}
export -f compile check serve
programs=("$FIXTURES"/pass/*.atto "$FIXTURES"/reject/*.atto)
# The first program also compiles the shared runtime objects.
status=0
bash -c 'check "$0"' "${programs[0]}" || status=1
printf '%s\0' "${programs[@]:1}" | xargs -0 -n1 -P "${JOBS:-6}" bash -c 'check "$0"' || status=1
for source in "$FIXTURES"/http/*.atto; do serve "$source" || status=1; done
exit $status
