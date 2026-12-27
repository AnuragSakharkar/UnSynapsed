// SPDX-License-Identifier: MIT
// KWin 5 calls windows "clients". Neither generation needs titles or app IDs.
(function () {
    const client = 'io.github.remesis.UnSynapsed.FocusClient';
    const timer = new QTimer();
    timer.singleShot = true;
    let epoch = 0;
    let request = 0;
    let focused = null;
    let owner = '';

    function report() {
        const serial = ++request;
        // KWin does not invoke the callback if a D-Bus call fails.
        timer.start(3000);
        if (!owner) {
            const query = (method, callback) => callDBus('org.freedesktop.DBus',
                '/org/freedesktop/DBus', 'org.freedesktop.DBus', method, client, callback);
            query('NameHasOwner', function (running) {
                if (!running || request !== serial)
                    return;
                query('GetNameOwner', function (name) {
                    if (request === serial && name) {
                        owner = name;
                        report();
                    }
                });
            });
            return;
        }
        const window = workspace.activeWindow || workspace.activeClient;
        const pid = window ? Number(window.pid) : 0;
        const active = pid > 0 && window === focused && !window.minimized &&
            !window.specialWindow && !workspace.showingDesktop;
        const body = active ? {pid: pid, id: epoch, fullscreen: !!window.fullScreen} : null;
        const destination = owner;
        owner = '';
        callDBus(destination, '/io/github/remesis/UnSynapsed/Focus',
            'io.github.remesis.UnSynapsed.Focus1', 'Report', JSON.stringify(body),
            function (delay) {
                if (request === serial) {
                    owner = destination;
                    timer.start(Math.max(150, Math.min(3000, Number(delay) || 3000)));
                }
            });
    }

    function focus() {
        ++epoch;
        if (focused && focused.fullScreenChanged)
            focused.fullScreenChanged.disconnect(report);
        focused = workspace.activeWindow || workspace.activeClient;
        if (focused && focused.fullScreenChanged)
            focused.fullScreenChanged.connect(report);
        report();
    }

    timer.timeout.connect(report);
    (workspace.windowActivated || workspace.clientActivated).connect(focus);
    if (workspace.showingDesktopChanged)
        workspace.showingDesktopChanged.connect(focus);
    focus();
})();
