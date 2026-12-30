#!/bin/sh
if [ "$(readlink /usr/bin/voxtype 2>/dev/null)" = /usr/lib/voxtype/voxtype ]; then
    rm -f /usr/bin/voxtype
fi
