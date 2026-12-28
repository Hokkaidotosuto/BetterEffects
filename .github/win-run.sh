#!/bin/bash
# The test programs of the Windows job go through this. The first one is held up while the released programs are built (the job's turn is worth more than a second one's) and given to tmp/pi-win-out2.
if mkdir "$RUNNER_TEMP/once" 2>/dev/null; then
  ( unset CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER; O="$RUNNER_TEMP/out2"; mkdir -p "$O/after"
    cd "$GITHUB_WORKSPACE"; git rev-parse HEAD > "$O/of"
    CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --locked --release -p bae -p bae-aex-runner 2>&1 | tail -30 > "$O/build.txt"
    cp target/release/bae.exe target/release/bae-aex-runner.exe "$O/after/"
    cd "$O" && git init -q -b out && git config user.name 'github-actions[bot]' && git config user.email '41898282+github-actions[bot]@users.noreply.github.com' && git add -A . && git commit -q -m "of $(cat of)" && git -c "http.https://github.com/.extraheader=AUTHORIZATION: basic $(printf 'x-access-token:%s' "$TOKEN" | base64 -w0)" push -q -f "https://github.com/$GITHUB_REPOSITORY" out:refs/heads/tmp/pi-win-out2 ) > "$RUNNER_TEMP/once/log" 2>&1
fi
exec "$@"
