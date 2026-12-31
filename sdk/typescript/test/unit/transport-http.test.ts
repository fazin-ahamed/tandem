// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { createServer, type RequestListener } from 'node:http';
import { describe, it } from 'node:test';
import { Tandem, TandemError } from '../../src/index.js';

async function local(listener:RequestListener, check:(baseUrl:string)=>Promise<void>) {
  const server=createServer(listener);
  await new Promise<void>((resolve,reject)=>{server.once('error',reject);server.listen(0,'127.0.0.1',resolve)});
  try {
    const addr=server.address();
    assert.ok(addr && typeof addr!=='string');
    await check(`http://127.0.0.1:${addr.port}`);
  } finally {
    server.closeAllConnections();
    await new Promise<void>(r=>server.close(()=>r()));
  }
}

describe('loopback transport lifetime',()=>{
  it('real HTTP body stall retries a read without returning partial JSON', async()=>{
    let attempts=0;
    await local((_req,res)=>{
      attempts++;
      res.writeHead(200,{'content-type':'application/json'});
      if(attempts===1) { res.write('{"handle":'); return; }
      res.end('{"handle":"ada"}');
    },async baseUrl=>{
      const c=new Tandem({baseUrl,accessToken:'local-opaque-test-token',timeoutMs:150,retries:1,retryBaseDelayMs:2});
      assert.equal((await c.me.get()).handle,'ada');
      assert.equal(attempts,2);
    });
  });
  it('real HTTP grant change during request returns no stale result',async()=>{
    let seen=0;
    let release!:()=>void;
    const arrived=new Promise<void>(resolve=>release=resolve);
    let finish!:()=>void;
    await local((_req,res)=>{
      seen++;finish=()=>{res.writeHead(200,{'content-type':'application/json'});res.end('{"handle":"ada"}')};release();
    },async baseUrl=>{
      const c=new Tandem({baseUrl,accessToken:'local-opaque-test-token',timeoutMs:2000,retries:1});
      const pending=c.me.get();
      await arrived;
      c.setAccessToken('other-local-test-token');
      finish();
      await assert.rejects(pending,(e:unknown)=>e instanceof TandemError&&e.code==='authorization_changed');
      assert.equal(seen,1);
    });
  });
});

describe('loopback known HTTP response', () => {
  it('503 headers and a long Retry-After still apply if the body stream breaks', async () => {
    let attempts = 0;
    let cut: (() => void) | undefined;
    await local((_req, res) => {
      ++attempts;
      if (attempts !== 1) { res.writeHead(200, {'content-type':'application/json'}); res.end('{"handle":"no"}'); return; }
      res.writeHead(503, {'content-type':'application/problem+json','retry-after':'120','x-request-id':'loopback'});
      res.write('{"detail":');
      cut = () => res.destroy();
    }, async (baseUrl) => {
      const c = new Tandem({baseUrl, accessToken:'local-test', timeoutMs:3000, maxRetryAfterMs:2000, retries:1, retryBaseDelayMs:1,
        // Use real HTTP; sever the connection *after* native fetch has delivered headers to the client.
        fetch: async (url, init) => { const r = await fetch(url, init); if (r.status === 503) setImmediate(() => cut?.()); return r; }});
      await assert.rejects(c.me.get(), (e:unknown) => e instanceof TandemError && e.status === 503 && e.requestId === 'loopback' && e.retryAfterSeconds === 120);
      assert.equal(attempts, 1);
    });
  });
});
