_zestfiles() {
    local word=${COMP_WORDS[COMP_CWORD]} last=${COMP_WORDS[COMP_CWORD - 1]} earlier
    COMPREPLY=()
    for earlier in "${COMP_WORDS[@]:1:COMP_CWORD-1}"; do
        [[ $earlier == -- ]] && return
    done
    case $last in
        -s | --select | -p | --properties | =) return ;;
    esac
    if [[ $word == -* ]]; then
        mapfile -t COMPREPLY < <(compgen -W '-n --new-window -s --select -p --properties --choose --service --portal -h --help -V --version' -- "$word")
    elif [[ -n $word && -z $(compgen -f -- "$word") ]]; then
        mapfile -t COMPREPLY < <(compgen -W 'trash: recent: network:' -- "$word")
    fi
}

complete -o default -F _zestfiles zestfiles
