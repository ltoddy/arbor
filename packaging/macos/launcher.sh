#!/bin/sh

app="$HOME/Applications/Arbor.app"
repository=${1:-.}
case "$repository" in
    /*) ;;
    *) repository="$PWD/$repository" ;;
esac

"$app/Contents/MacOS/arbor" --check-repository "$repository" || exit $?
exec /usr/bin/open -n -a "$app" --args "$repository"
