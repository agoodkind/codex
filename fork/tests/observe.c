// Identify a macOS process or wait for an exec or exit notification.
#include <err.h>
#include <libproc.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/event.h>
#include <sys/sysctl.h>
#include <time.h>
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

// The question picker hides the status line. Check only the resume arguments.
static void check_resume(pid_t pid, const char *thread) {
    int limit;
    size_t length = sizeof(limit);
    int max_args[] = {CTL_KERN, KERN_ARGMAX};
    if (sysctl(max_args, 2, &limit, &length, NULL, 0) || limit <= 0)
        err(1, "KERN_ARGMAX");
    length = (size_t)limit;
    char *buffer = malloc(length);
    if (!buffer)
        err(1, "malloc");
    int args[] = {CTL_KERN, KERN_PROCARGS2, pid};
    if (sysctl(args, 3, buffer, &length, NULL, 0))
        err(1, "KERN_PROCARGS2(%d)", pid);
    int count;
    if (length < sizeof(count))
        errx(1, "Missing argument count for PID %d", pid);
    memcpy(&count, buffer, sizeof(count));
    // macOS stores the executable path and padding before argv.
    char *end = buffer + length;
    char *arg = memchr(buffer + sizeof(count), '\0', length - sizeof(count));
    if (!arg)
        errx(1, "Missing executable for PID %d", pid);
    while (arg < end && !*arg)
        arg++;
    const char *previous = NULL;
    for (int i = 0; i < count; i++) {
        char *stop = memchr(arg, '\0', end - arg);
        if (!stop)
            errx(1, "Incomplete arguments for PID %d", pid);
        if (previous && !strcmp(previous, "resume") && !strcmp(arg, thread)) {
            free(buffer);
            return;
        }
        previous = arg;
        arg = stop + 1;
    }
    errx(1, "CLI child %d did not resume the original thread", pid);
}

int main(int argc, char **argv) {
    if (argc == 4 && !strcmp(argv[1], "resume") && atoi(argv[2]) > 0) {
        check_resume(atoi(argv[2]), argv[3]);
        return 0;
    }
    if (argc != 3 || atoi(argv[2]) <= 0)
        errx(1, "Use observe process|children|exec|exit PID or observe resume PID THREAD");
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
        printf("%llu\n", clock_gettime_nsec_np(CLOCK_REALTIME) / 1000000ULL);
    } else {
        errx(1, "Invalid operation");
    }
    return 0;
}
