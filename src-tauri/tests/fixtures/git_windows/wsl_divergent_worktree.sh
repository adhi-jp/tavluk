        git worktree add other
        echo here > "$1"
        git commit -am here
        echo there > other/"$1"
        git -C other commit -am there
