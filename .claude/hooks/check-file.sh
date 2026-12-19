#!/usr/bin/env bash
# PostToolUse hook: format and lint the file Claude just edited.
# Exit 2 feeds the problems back to Claude so it fixes them right away.
set -u
file=$(node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>{try{process.stdout.write(JSON.parse(s).tool_input?.file_path??"")}catch{}})')
[ -z "$file" ] || [ ! -f "$file" ] && exit 0
root="${CLAUDE_PROJECT_DIR:-$(git rev-parse --show-toplevel)}"

case "$file" in
  "$root"/web/src/*|"$root"/web/e2e/*)
    case "$file" in *.ts|*.tsx|*.css|*.json) ;; *) exit 0 ;; esac
    [ -x "$root/web/node_modules/.bin/biome" ] || exit 0
    cd "$root/web" || exit 0
    out=$(./node_modules/.bin/biome check --write "$file" 2>&1) || { echo "$out" >&2; exit 2; }
    ;;
  "$root"/engine/*.rs)
    command -v rustfmt >/dev/null || exit 0
    out=$(rustfmt --edition 2021 "$file" 2>&1) || { echo "$out" >&2; exit 2; }
    ;;
esac
exit 0
