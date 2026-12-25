# Integración de shell de "terminal": marcas OSC 133 (bloques de comandos) y OSC 7 (cwd).
# Este archivo vive en un ZDOTDIR temporal; lo primero es devolver todo al usuario.
if [[ -n "${TERMINAL_ORIG_ZDOTDIR-}" ]]; then
  export ZDOTDIR="$TERMINAL_ORIG_ZDOTDIR"
else
  unset ZDOTDIR
fi
unset TERMINAL_ORIG_ZDOTDIR

# Su .zshenv de verdad (el resto de archivos ya los lee zsh desde el ZDOTDIR original).
[[ -r "${ZDOTDIR:-$HOME}/.zshenv" ]] && source "${ZDOTDIR:-$HOME}/.zshenv"

if [[ -o interactive && "$TERM_PROGRAM" == terminal && -z "${_ti_loaded-}" ]]; then
  _ti_loaded=1

  # fin del comando anterior: solo si de verdad corrió algo desde el último prompt
  _ti_d() {
    local ret=$?
    if [[ -n "$_ti_ran" ]]; then
      printf '\e]133;D;%s\a' "$ret"
      _ti_ran=
    fi
    return $ret
  }

  # inicio del prompt + cwd; la marca B va al final de PS1 (ancho cero con %{ %})
  _ti_ab() {
    local ret=$?
    printf '\e]133;A\a'
    _ti_osc7
    [[ $ret == 127 ]] && rehash # comando no encontrado: quizá se acaba de instalar
    _ti_cmds
    [[ "$PS1" == *$'\e]133;B\a'* ]] || PS1="${PS1}%{"$'\e]133;B\a'"%}"
    return $ret
  }

  # nombres de comandos para colorear lo que escribes (OSC 6973): alias, funciones (sin las `_` de completado),
  # builtins, palabras reservadas y el hash de PATH. Solo se reenvía si cambió la cantidad (~20 KB; un `rehash` o un alias nuevo lo cambia).
  _ti_cmds() {
    local sig="${#aliases}:${#functions}:${#commands}"
    [[ "$sig" == "$_ti_sig" ]] && return
    _ti_sig=$sig
    printf '\e]6973;cmds;%s\a' "${(j: :)${(k)aliases}} ${(j: :)${(k)functions:#_*}} ${(j: :)${(k)builtins}} ${(j: :)${(k)reswords}} ${(j: :)${(k)commands}}"
  }

  _ti_c() { _ti_ran=1; printf '\e]133;C\a' }

  _ti_osc7() {
    emulate -L zsh
    setopt extended_glob
    local LC_ALL=C
    printf '\e]7;file://%s%s\a' "$HOST" "${PWD//(#m)[^a-zA-Z0-9\/._~-]/%${(l:2::0:)$(( [##16] #MATCH ))}}"
  }

  # Los precmd nuevos del .zshrc (oh-my-zsh/p10k) se añaden después de estos, así que en el primer
  # prompt _ti_init reordena: D primero y A/B al último (zsh no ejecuta lo añadido a mitad del bucle,
  # por eso A/B ya están registrados desde aquí).
  _ti_init() {
    precmd_functions=(_ti_d ${precmd_functions:#_ti_*} _ti_ab)
    # el primer prompt ya tuvo sus precmd: si alguien reescribió PS1 después de _ti_ab, B se pone aquí
    autoload -Uz add-zle-hook-widget
    add-zle-hook-widget line-init _ti_line_init
  }
  _ti_line_init() {
    add-zle-hook-widget -d line-init _ti_line_init
    [[ "$PS1" == *$'\e]133;B\a'* ]] && return
    PS1="${PS1}%{"$'\e]133;B\a'"%}"
    zle reset-prompt
  }
  precmd_functions=(_ti_d _ti_init $precmd_functions _ti_ab)
  preexec_functions+=(_ti_c)
  chpwd_functions+=(_ti_osc7)
fi
