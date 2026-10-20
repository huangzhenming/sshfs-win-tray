#!/bin/sh
# Fails if the exe imports a DLL that is not part of every Windows install.
# Keeping this list short is how the project stays working on new Windows
# versions ("Lean" in the README). Run inside the build image:
#   ./build.sh sh ci/check-imports.sh
set -e
EXE=${1:-target/x86_64-pc-windows-gnu/release/sshfs-win-tray.exe}
ALLOWED="advapi32.dll bcrypt.dll comctl32.dll comdlg32.dll crypt32.dll gdi32.dll kernel32.dll
msvcrt.dll ntdll.dll ole32.dll shell32.dll user32.dll uxtheme.dll"

status=0
for dll in $(x86_64-w64-mingw32-objdump -p "$EXE" | awk '/DLL Name/ {print tolower($3)}' | sort -u); do
    if echo " $ALLOWED " | tr '\n' ' ' | grep -q " $dll "; then
        echo "ok        $dll"
    else
        echo "NOT ALLOWED $dll"
        status=1
    fi
done
exit $status
