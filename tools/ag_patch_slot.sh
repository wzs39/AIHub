#!/bin/sh
# AIHub 账号卷内 Antigravity CLI 地区补丁（等长字节替换，可逆）。
# 在 aihub-agy-home-{n} 挂载为 /home/coach 的容器内运行。
# 用法: sh ag_patch_slot.sh [status|patch|unpatch]
#   status   —— 查看该账号 CLI 补丁状态
#   patch    —— ineligible -> inexigible，绕过本地地区资格比较
#   unpatch  —— 还原
# 目标可用 AGY_BIN 覆盖；默认 ~/.local/bin/agy（账号终端实际执行的二进制）。
# 纯本地文件操作，不联网、不改凭据、不改路由。

mode="${1:-status}"
target="${AGY_BIN:-/home/coach/.local/bin/agy}"
FROM=ineligible
TO=inexigible

if [ ! -f "$target" ]; then
  printf 'STATE=none PATH=%s\n' "$target"
  exit 0
fi

count_from() { LC_ALL=C grep -ao "$1" "$target" 2>/dev/null | wc -l | tr -d ' '; }

a=$(count_from "$FROM")
b=$(count_from "$TO")

case "$mode" in
  status)
    if [ "$a" -gt 0 ]; then
      printf 'STATE=unpatched A=%s B=%s PATH=%s\n' "$a" "$b" "$target"
    elif [ "$b" -gt 0 ]; then
      printf 'STATE=patched A=%s B=%s PATH=%s\n' "$a" "$b" "$target"
    else
      printf 'STATE=missing A=%s B=%s PATH=%s\n' "$a" "$b" "$target"
    fi
    ;;
  patch)
    if [ "$a" -eq 0 ] && [ "$b" -gt 0 ]; then
      printf 'STATE=patched ALREADY=1 A=%s B=%s\n' "$a" "$b"; exit 0
    fi
    if [ "$a" -eq 0 ]; then
      printf 'STATE=missing ERR=no-signature A=%s B=%s\n' "$a" "$b"; exit 2
    fi
    if ! perl -pi -e "s/$FROM/$TO/g" "$target" 2>/tmp/agp.err; then
      printf 'STATE=error ERR=perl-write\n'; exit 3
    fi
    a2=$(count_from "$FROM"); b2=$(count_from "$TO")
    if [ "$a2" -eq 0 ] && [ "$b2" -gt 0 ]; then
      printf 'STATE=patched A=%s B=%s CHANGED=%s\n' "$a2" "$b2" "$a"; exit 0
    fi
    printf 'STATE=error A=%s B=%s\n' "$a2" "$b2"; exit 4
    ;;
  unpatch)
    if [ "$b" -eq 0 ] && [ "$a" -gt 0 ]; then
      printf 'STATE=unpatched ALREADY=1 A=%s B=%s\n' "$a" "$b"; exit 0
    fi
    if [ "$b" -eq 0 ]; then
      printf 'STATE=missing ERR=no-signature A=%s B=%s\n' "$a" "$b"; exit 2
    fi
    if ! perl -pi -e "s/$TO/$FROM/g" "$target" 2>/tmp/agp.err; then
      printf 'STATE=error ERR=perl-write\n'; exit 3
    fi
    a2=$(count_from "$FROM"); b2=$(count_from "$TO")
    if [ "$b2" -eq 0 ] && [ "$a2" -gt 0 ]; then
      printf 'STATE=unpatched A=%s B=%s CHANGED=%s\n' "$a2" "$b2" "$b"; exit 0
    fi
    printf 'STATE=error A=%s B=%s\n' "$a2" "$b2"; exit 4
    ;;
  *)
    printf 'ERR=unknown-mode\n'; exit 9
    ;;
esac
