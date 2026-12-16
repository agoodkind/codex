// Identify a macOS process or wait for an exec or exit notification.
#include <err.h>
#include <libproc.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/event.h>
#include <unistd.h>

static void identify(pid_t pid) {
    struct proc_bsdinfo info;
    char image[PROC_PIDPATHINFO_MAXSIZE];
    if (proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, sizeof(info)) != sizeof(info))
        err(1, "proc_pidinfo(%d)", pid);
    if (proc_pidpath(pid, image, sizeof(image)) <= 0)
        err(1, "proc_pidpath(%d)", pid);
    printf("%d\t%llu.%06llu\t%s\n", pid, info.pbi_start_tvsec,
           info.pbi_start_tvusec, image);
}

int main(int argc, char **argv) {
    if (argc != 3 || atoi(argv[2]) <= 0)
        errx(1, "Use observe process|children|exec|exit PID");
    pid_t pid = atoi(argv[2]);
    if (!strcmp(argv[1], "process")) {
        identify(pid);
    } else if (!strcmp(argv[1], "children")) {
        pid_t children[64];
        int bytes = proc_listpids(PROC_PPID_ONLY, pid, children, sizeof(children));
        if (bytes <= 0 || bytes == sizeof(children))
            errx(1, "Cannot list all children of %d", pid);
        for (size_t i = 0; i < bytes / sizeof(pid_t); i++)
            identify(children[i]);
    } else if (!strcmp(argv[1], "exit") || !strcmp(argv[1], "exec")) {
        unsigned int note = !strcmp(argv[1], "exit") ? NOTE_EXIT : NOTE_EXEC;
        int queue = kqueue();
        if (queue < 0)
            err(1, "kqueue");
        struct kevent event;
        EV_SET(&event, pid, EVFILT_PROC, EV_ADD | EV_ONESHOT, note, 0, NULL);
        if (kevent(queue, &event, 1, NULL, 0, NULL) != 0)
            err(1, "register %s of %d", argv[1], pid);
        identify(pid);
        fflush(stdout);
        if (kevent(queue, NULL, 0, &event, 1, NULL) != 1)
            err(1, "observe %s of %d", argv[1], pid);
        if ((event.flags & EV_ERROR) || !(event.fflags & note))
            errx(1, "Missing %s notification for %d", argv[1], pid);
    } else {
        errx(1, "Invalid operation");
    }
    return 0;
}
