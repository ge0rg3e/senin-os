#!/bin/bash
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$(dirname "$0")/.."
sed -e "s|^base=.*|base=$work|" -e "s|^state=.*|state=$work/state|" \
    -e "s|/proc/cmdline|$work/cmdline|" distro/vm/senin-xclient > "$work/start"
cd "$work"
mkdir old new
ln -s old previous
ln -s new current
cat > new/senin-compositor <<'EOF'
#!/bin/sh
echo "${0%/*} ${SENIN_RENDERER-auto} ${SENIN_SAFE_MODE-0} $*" > result
exit "${EXIT_STATUS-0}"
EOF
chmod +x new/senin-compositor
cp new/senin-compositor old/
run() {
    local status=0
    EXIT_STATUS=$1 sh start --greeter || status=$?
    test "$status" = "$1"
    grep -Fq "$work/$2 $3 --session --greeter --desktop" result
    test "$(readlink current)" = new
}
echo 'quiet senin.safe=1 splash' > cmdline
run 0 new 'software 1'
echo quiet > cmdline
run 1 new 'auto 0'
run 1 new 'software 1'
run 0 old 'software 1'
run 0 new 'auto 0'
run 124 new 'auto 0'
run 0 new 'software 1'
run 1 new 'auto 0'
ln -sfn old current
EXIT_STATUS=0 sh start --greeter
grep -Fq "$work/old auto 0" result
