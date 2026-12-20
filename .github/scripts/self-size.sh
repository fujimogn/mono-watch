#!/usr/bin/env bash
set -euo pipefail

binary=$1
base=$RUNNER_TEMP/mono-watch-size/record.json
next=$RUNNER_TEMP/mono-watch-current.json
conditions="release; RUSTFLAGS=${RUSTFLAGS:-}"

printf '### mono-watch release binary size\n\n' >> "$GITHUB_STEP_SUMMARY"
if ! timeout -k 1s 15s "$binary" track "$binary" --name mono-watch \
    --triple "$(rustc --print host-tuple)" --rustc "$(rustc -V)" \
    --build-conditions "$conditions" --commit "$GITHUB_SHA" \
    --cache-dir "$RUNNER_TEMP/mono-watch-track" --record-out "$next" \
    --own-crates mono_watch --scope own --top 8 > "$RUNNER_TEMP/mono-watch-size.txt"; then
    printf 'The current build could not be measured. See the job log.\n' >> "$GITHUB_STEP_SUMMARY"
    exit 0
fi

report=$RUNNER_TEMP/mono-watch-size.txt
if [[ -f "$base" ]] && ! cmp -s "$base" "$next"; then
    if timeout -k 1s 15s "$binary" diff "$base" "$next" \
        --own-crates mono_watch --scope own --top 8 > "$RUNNER_TEMP/mono-watch-diff.txt"; then
        report=$RUNNER_TEMP/mono-watch-diff.txt
    else
        printf 'The main record could not be compared. Here are the current sizes.\n\n' >> "$GITHUB_STEP_SUMMARY"
    fi
else
    printf 'No earlier main record with matching build settings was restored.\n\n' >> "$GITHUB_STEP_SUMMARY"
fi

{
    printf '\x60\x60\x60text\n'
    cat "$report"
    printf '\x60\x60\x60\n'
} >> "$GITHUB_STEP_SUMMARY"

mkdir -p "$(dirname "$base")"
mv "$next" "$base"
printf 'recorded=true\n' >> "$GITHUB_OUTPUT"
