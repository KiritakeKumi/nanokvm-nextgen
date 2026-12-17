# Shared BusyBox service control. Never signal a recycled PID.
umask 077
pidfile=/run/$name.pid
running() {
    [ -f "$pidfile" ] && read -r pid < "$pidfile" || return 1
    case "$pid" in ""|*[!0-9]*|0|1) return 1 ;; esac
    [ "$(readlink "/proc/$pid/exe")" = "/usr/bin/$name" ]
}
start() {
    running && return 0
    [ -x "/usr/bin/$name" ] || return 1
    launch
}
stop() {
    if running; then
        kill "$pid" || return 1
        for i in 1 2 3 4 5; do
            running || break
            sleep 1
        done
        running && return 1
    fi
    rm -f "$pidfile"
}
case "$1" in
    start) start ;;
    stop) stop ;;
    status) running ;;
    restart) stop && start ;;
    *) exit 1 ;;
esac
