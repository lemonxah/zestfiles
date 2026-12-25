_zestfiles_locations() {
    _alternative \
        'files:file or folder:_files' \
        'places:place:(trash: recent: network:)'
}

_zestfiles() {
    _arguments -s -S \
        '(-n --new-window)'{-n,--new-window}'[always open a window, without the last tabs]' \
        '*'{-s,--select=}'[open the folder of a path and select it]:path:_files' \
        '*'{-p,--properties=}'[show the properties of a path]:path:_files' \
        '(-)--choose[choose a file and print it]' \
        '(-)--service[answer org.freedesktop.FileManager1 on the session bus]' \
        '(-)--portal[show the file dialogs of other programs, for the portal]' \
        '(-)'{-h,--help}'[print the help text]' \
        '(-)'{-V,--version}'[print the version]' \
        '*:location:_zestfiles_locations'
}

compdef _zestfiles zestfiles
