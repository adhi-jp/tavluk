        mkdir -p "${4#/}" empty/.git/x dangling head/.git
        git init "${5#/}"
        mkdir "${5#/}/b"
        ln -s missing dangling/.git
        ln -s missing head/.git/HEAD
        ln -s "${5#/}/b" to-nested
        ln -s "$PWD$4" to-sub
        ln -s /mnt/c/Windows to-drive
