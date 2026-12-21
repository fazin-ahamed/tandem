#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Postgres queue-plan fixture, not a server load test. No existing DB URI is accepted.
Requires PostgreSQL (initdb, pg_ctl, btree_gist), Python 3, and a system libpq.
Example: python3 queue-index-fixture.py --pg-bin /usr/lib/postgresql/17/bin
"""
import argparse
import ctypes as C
import ctypes.util
import json
import os
import pathlib
import secrets
import socket
import subprocess
import tempfile
import time
base = pathlib.Path(__file__).resolve().parents[2]
lib_name = ctypes.util.find_library('pq')
if not lib_name:
    raise SystemExit('local PostgreSQL libpq is required')
lib = C.CDLL(lib_name)
P = C.c_void_p
S = C.c_char_p
I = C.c_int

def f(name, ret, *args):
    fn = getattr(lib, name)
    fn.argtypes = args
    fn.restype = ret
    return fn
connect = f('PQconnectdb', P, S)
ok = f('PQstatus', I, P)
finish = f('PQfinish', None, P)
ex = f('PQexec', P, P, S)
st = f('PQresultStatus', I, P)
error = f('PQresultErrorMessage', S, P)
connerror = f('PQerrorMessage', S, P)
rows = f('PQntuples', I, P)
cols = f('PQnfields', I, P)
get = f('PQgetvalue', S, P, I, I)
clear = f('PQclear', None, P)

def sql(c, q):
    res = ex(c, q.encode())
    if not res:
        raise RuntimeError('libpq could not allocate a result')
    try:
        if st(res) not in (1, 2):
            raise RuntimeError(error(res).decode().strip())
        return [[get(res, i, j).decode() for j in range(cols(res))] for i in range(rows(res))]
    finally:
        clear(res)

def read_plans(c):
    """Exercise distinct deadlines and freshly changed, not all-visible, heap pages."""
    sql(c, "INSERT INTO users(id,handle) SELECT lpad(to_hex(n),32,'0')::uuid,'member-'||n FROM generate_series(1,10000) n")
    q = 'SELECT user_id FROM dirty_users WHERE due_at <= now() ORDER BY due_at LIMIT 32'

    def observe():
        p = json.loads(sql(c, 'EXPLAIN (ANALYZE,BUFFERS,FORMAT JSON,TIMING OFF) ' + q)[0][0])[0]['Plan']
        stack = [p]
        ops = []
        while stack:
            x = stack.pop()
            ops.append([x['Node Type'], x['Actual Rows'], x.get('Rows Removed by Filter', 0), x.get('Heap Fetches')])
            stack.extend(x.get('Plans', []))
        return ({'root_blocks': p['Shared Hit Blocks'] + p['Shared Read Blocks'], 'plan': ops}, sql(c, q))
    report = {'rows': []}
    for population, due in [(10, 0), (10, 10), (1000, 100), (10000, 0), (10000, 100), (10000, 10000)]:
        sql(c, 'truncate table dirty_users')
        sql(c, f"insert into dirty_users(user_id,due_at) select lpad(to_hex(n),32,'0')::uuid,\n                now()+case when n<={due} then interval '-1 day' else interval '1 day' end+n*interval '1 millisecond'\n                from generate_series(1,{population}) n order by (n*541)%10000")
        sql(c, 'analyze dirty_users')
        old, expected = observe()
        spec = {'queue': population, 'due': due, 'baseline': old}
        for ix, ddl in [('narrow', '(due_at)'), ('cover', '(due_at) INCLUDE (user_id)')]:
            sql(c, 'create index fixture_due_index on dirty_users' + ddl)
            stats, found = observe()
            assert found == expected, (population, due, ix, found, expected)
            stats['index_bytes'] = int(sql(c, "select pg_relation_size('fixture_due_index')")[0][0])
            spec[ix] = stats
            sql(c, 'drop index fixture_due_index')
        report['rows'].append(spec)
    return report['rows']

def write_plans(c):
    """Use identical 32-iteration schedules with or without the narrow index."""
    sql(c, "INSERT INTO users(id,handle) SELECT lpad(to_hex(n),32,'0')::uuid,'worker-'||n FROM generate_series(1,10064) n")

    def change(stmt):
        p = json.loads(sql(c, 'EXPLAIN (ANALYZE,BUFFERS,WAL,FORMAT JSON,TIMING OFF) ' + stmt)[0][0])[0]['Plan']
        return [p.get('WAL Records', 0), p.get('WAL FPI', 0), p.get('WAL Bytes', 0), p['Shared Hit Blocks'] + p['Shared Read Blocks']]
    out = {'columns': ['wal_records', 'wal_full_page_images', 'wal_bytes', 'shared_buffer_visits'], 'variants': {}}
    for indexed in (False, True):
        sql(c, 'truncate table dirty_users')
        sql(c, "insert into dirty_users(user_id,due_at) select lpad(to_hex(n),32,'0')::uuid,now()+n*interval '1 millisecond' from generate_series(1,10000) n order by (n*541)%10000")
        sql(c, 'analyze dirty_users')
        results = {}
        if indexed:
            wal = sql(c, 'select pg_current_wal_insert_lsn()')[0][0]
            t = time.perf_counter()
            sql(c, 'create index concurrently fixture_due_index on dirty_users(due_at)')
            elapsed = time.perf_counter() - t
            assert sql(c, "select indisvalid,indisready from pg_index where indexrelid='fixture_due_index'::regclass") == [['t', 't']]
            results['online_build'] = {'size_bytes': int(sql(c, "select pg_relation_size('fixture_due_index')")[0][0]), 'wal_delta': int(sql(c, f"select pg_wal_lsn_diff(pg_current_wal_insert_lsn(),'{wal}')")[0][0]), 'seconds_local_shared_host': round(elapsed, 5)}
        actions = {'new_native_queue': [], 'repeat_distinct_seq': [], 'repeat_hot_seq': [], 'retry_due_at': [], 'worker_delete': []}
        for n in range(1, 33):

            def idof(i):
                return f"lpad(to_hex({i}),32,'0')::uuid"

            def q(i):
                return f"insert into dirty_users(user_id,due_at) values({idof(i)},now()+3000*interval '1 millisecond') on conflict(user_id) do update set seq=dirty_users.seq+1"
            actions['new_native_queue'].append(change(q(10000 + n)))
            actions['repeat_distinct_seq'].append(change(q(n)))
            actions['repeat_hot_seq'].append(change(q(200)))
            actions['retry_due_at'].append(change(f"update dirty_users set due_at=now()+60000*interval '1 millisecond' where user_id={idof(400 + n)}"))
            actions['worker_delete'].append(change(f'delete from dirty_users where user_id={idof(800 + n)} and seq=1'))
        for name, items in actions.items():
            results[name] = [sum(v) for v in zip(*items)]
        out['variants']['indexed' if indexed else 'baseline'] = results
    return out

def fresh(pg_bin, pg_lib, probe):
    env = dict(os.environ)
    if pg_lib:
        env['LD_LIBRARY_PATH'] = str(pg_lib) + ':' + env.get('LD_LIBRARY_PATH', '')

    def cmd(*argv):
        subprocess.run(argv, env=env, check=True, timeout=90, stdout=subprocess.DEVNULL)
    with tempfile.TemporaryDirectory(prefix='tandem-queue-') as td:
        root = pathlib.Path(td)
        data = root / 'data'
        pw = root / 'pw'
        password = secrets.token_urlsafe(24)
        pw.write_text(password + '\n')
        pw.chmod(384)
        cmd(pg_bin / 'initdb', '-D', data, '-U', 'fixture', '-A', 'scram-sha-256', '--pwfile', pw, '--locale=C')
        pw.unlink()
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        ctl = pg_bin / 'pg_ctl'
        cmd(ctl, '-D', data, '-l', root / 'log', '-o', f"-c listen_addresses=127.0.0.1 -c unix_socket_directories='' -p {port}", '-w', 'start')
        conn = None
        try:
            conn = connect(f'host=127.0.0.1 port={port} connect_timeout=5 user=fixture dbname=postgres password={password}'.encode())
            if ok(conn):
                raise RuntimeError(connerror(conn).decode())
            for path in sorted((base / 'migrations').glob('*.sql')):
                if int(path.name.split('_')[0]) <= 30:
                    sql(conn, path.read_text())
            ver = sql(conn, 'show server_version')[0][0]
            return (ver, probe(conn))
        finally:
            if conn:
                finish(conn)
            cmd(ctl, '-D', data, '-m', 'fast', '-w', 'stop')
if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--pg-bin', required=True, type=pathlib.Path)
    parser.add_argument('--pg-lib', type=pathlib.Path, help='optional shared library folder for the postgres distribution')
    args = parser.parse_args()
    version, read = fresh(args.pg_bin, args.pg_lib, read_plans)
    version_w, write = fresh(args.pg_bin, args.pg_lib, write_plans)
    assert version == version_w
    print(json.dumps({'base': 'b8182a984b6423dc95c9e4b1cb6d23046e67c78a', 'postgres': version, 'scope': 'synthetic local database fixture; not application throughput, user concurrency, or a shipped index', 'read_plan_node_columns': ['node', 'actual_rows', 'removed_by_filter', 'heap_fetches_or_null'], 'read': read, 'write_operations_per_case': 32, 'write': write}, indent=2))
