#!/bin/bash
# Check the configuration read by senin-xclient in the final image.
set -euo pipefail
awk '
    /<desktops>/ { desktops = 1 }
    desktops && /<number>[[:space:]]*1[[:space:]]*<\/number>/ { single = 1 }
    desktops && /<popupTime>[[:space:]]*0[[:space:]]*<\/popupTime>/ { quiet = 1 }
    /<\/desktops>/ { desktops = 0 }
    /<keybind[[:space:]]+key="((W|A)-(S-)?Tab|S-(W|A)-Tab)"/ ||
    /<action[[:space:]]+name="(GoToDesktop|SendToDesktop)"/ {
        print "Unexpected Openbox binding: " $0 > "/dev/stderr"
        conflict = 1
    }
    END {
        if (!single || !quiet) print "Expected one desktop with no switch popup" > "/dev/stderr"
        exit !(single && quiet && !conflict)
    }
'
