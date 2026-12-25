#!/bin/sh
# Hook de Claude Code (Notification / Stop) -> aviso en conceptShell.
# Los hooks no tienen terminal (/dev/tty no existe), así que no se escribe nada: se devuelve JSON con
# `terminalSequence` y Claude Code emite el OSC 777. El mensaje viene de fuera: se limpia (sin control, sin ';', máx. 200).
msg=$(jq -r '.message // empty' 2>/dev/null | tr -d '\000-\037\177' | tr ';' ',' | cut -c1-200)
[ -n "$msg" ] || msg="Needs your attention"
seq=$(printf '\033]777;notify;Claude Code;%s\007' "$msg")
jq -nc --arg seq "$seq" '{terminalSequence: $seq}'
