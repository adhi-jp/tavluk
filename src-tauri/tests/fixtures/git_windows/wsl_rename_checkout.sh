        git init -b main
        git config user.name Test
        git config user.email test@example.invalid
        echo base > "$1"
        git add .
        git commit -m base
        mkdir child target
        touch "$3" target/skip.jpeg
        ln -s "$3" link.png
        git mv "$1" "$2"
