        cd other
        test ! -e monitor.called
        git config --unset core.fsmonitor
        printf '%s\n' '#!/bin/sh' 'echo $$ > helper.pid; echo $PPID > git.pid; exec sleep 60' > stall
        chmod +x stall
        git config filter.stall.clean ./stall
        echo '*.txt filter=stall' > .gitattributes
        echo edits > "$1"
