#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Disposable Linux tmux PTY, real offline recorder, synthetic prompt callbacks."""
import fcntl
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory
import termios
import time


def run(recorder, home):
    work = home / 'project'
    (work / '.git').mkdir(parents=True)
    (home / '.claude').mkdir()
    (home / 'bin').mkdir()
    tmux = shutil.which('tmux')
    (home / 'bin/tmux').symlink_to(tmux)
    env = {'HOME': str(home), 'TANDEM_HOME': str(home/'.local/share/tandem'),
           'PATH': str(home/'bin'), 'TERM': 'xterm', 'TMUX_TMPDIR': str(home),
           'SHELL': '/bin/sh', 'DBUS_SYSTEM_BUS_ADDRESS': 'unix:path=/nonexistent/tandem-fixture'}
    sock = home / f'tmux-{os.getuid()}' / 'default'
    sock.parent.mkdir(mode=0o700)
    server = [tmux, '-S', str(sock), '-f', '/dev/null']

    def call(*args, extra=None, body=None):
        return subprocess.run(args, input=body or '', env={**env, **(extra or {})},
                              cwd=work, check=True, capture_output=True, text=True,
                              timeout=15).stdout.strip()

    def metadata():
        return call(*server, 'display-message', '-p', '#{pid} #{pane_id}').split()

    call(*server, 'new-session', '-d', '-s', 'isolated', 'exec /usr/bin/cat >/dev/null')
    master, slave = os.openpty()
    termios.tcsetwinsize(slave, (24, 80))

    def own_terminal():
        os.setsid()
        fcntl.ioctl(0, termios.TIOCSCTTY, 0)

    client = subprocess.Popen([*server, 'attach-session', '-t', 'isolated'],
                              stdin=slave, stdout=slave, stderr=slave, cwd=work,
                              env=env, preexec_fn=own_terminal)
    os.close(slave)
    try:
        call(recorder, 'setup', '--offline', '--remote', '--only', 'claude',
             '--yes', '--no-auto-connect', '--no-repo-links')
        pid, original = metadata()
        assert client.poll() is None and call(*server,'list-clients','-F','#{session_attached}') == '1'
        state = home / '.local/share/tandem/state/recorder.sqlite3'

        deliveries = 0
        def submit(server_pid, pane, marker):
            nonlocal deliveries
            deliveries += 1
            call(recorder, 'hook', 'claude', '--managed',
                 extra={'TMUX': f'{sock},{server_pid},0', 'TMUX_PANE': pane},
                 body=json.dumps({'cwd':str(work), 'hook_event_name':'UserPromptSubmit',
                                  'prompt': 'fixture-private-' + marker, 'session_id': 'session'}))
            with sqlite3.connect(state.as_uri()+'?mode=ro', uri=True) as db:
                rows = db.execute("SELECT body FROM events WHERE event_type='human.prompt.submit' "
                                  "ORDER BY seq").fetchall()
                assert len(rows) == deliveries
                raw, = rows[-1]
            assert 'fixture-private-' not in raw and str(home) not in raw
            return json.loads(raw)['payload'].get('typed_ms')

        time.sleep(1.3)
        initial = submit(pid, original, 'initial')
        for _ in range(5):
            os.write(master, b'x')
            time.sleep(1.02)
        observed = submit(pid, original, 'active')
        replay = submit(pid, original, 'reuse')
        foreign = submit(int(pid)+1, original, 'other-server')
        call(*server, 'split-window', 'exec /usr/bin/cat >/dev/null')
        _, other = metadata()
        assert other != original
        switched = submit(pid, original, 'inactive-pane')
        baseline = submit(pid, other, 'new-pane')
        call(*server, 'set-window-option','synchronize-panes','on')
        sync = submit(pid, other, 'sync')
        metrics = dict(initial=initial, active=observed, reuse=replay, other_server=foreign,
                       inactive_pane=switched, new_pane=baseline, synchronized=sync)
        print(json.dumps(metrics))
        assert observed is not None and 2000 <= observed <= 6000
        assert initial in (0, None) and replay == 0 and baseline in (0, None)
        assert switched is None and foreign is None and sync is None
    finally:
        try:
            call(recorder, 'uninstall', '--yes')
        finally:
            subprocess.run([*server, 'kill-server'], env=env, capture_output=True, timeout=5)
            os.close(master)
            client.wait(timeout=5)


if __name__ == '__main__':
    with TemporaryDirectory(dir='/var/tmp', prefix='tmx-') as root:
        run(str(Path(sys.argv[1]).resolve(strict=True)), Path(root))
