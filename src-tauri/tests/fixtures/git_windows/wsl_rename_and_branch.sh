        git mv "$2" "$1"
        git branch other
        git branch --set-upstream-to=other
