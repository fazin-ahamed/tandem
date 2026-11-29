// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"math"
	"net"
	"net/http"
	"strings"
	"sync"
	"time"
)

// Built-in request limits, for hosts with no proxy of their own to apply them, such as Cloud Run. They match
// deploy/nginx.conf: 1,000 requests a second in all, and 20 a second per visitor for sign-in and pairing, each
// with short bursts. Each instance counts on its own.
const maxVisitors = 100_000

type allowance struct {
	left float64
	at   time.Time
}

type limiter struct {
	rate, burst float64
	mu          sync.Mutex
	visitors    map[string]allowance
}

func (l *limiter) allow(key string, now time.Time) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.visitors == nil {
		l.visitors = map[string]allowance{}
	}
	entry, known := l.visitors[key]
	if !known {
		if len(l.visitors) >= maxVisitors {
			l.prune(now)
		}
		entry = allowance{l.burst, now}
	}
	entry.left = math.Min(l.burst, entry.left+now.Sub(entry.at).Seconds()*l.rate)
	entry.at = now
	allowed := entry.left >= 1
	if allowed {
		entry.left--
	}
	l.visitors[key] = entry
	return allowed
}

// prune forgets visitors whose allowance has refilled, which changes nothing for them.
func (l *limiter) prune(now time.Time) {
	for key, entry := range l.visitors {
		if entry.left+now.Sub(entry.at).Seconds()*l.rate >= l.burst {
			delete(l.visitors, key)
		}
	}
	if len(l.visitors) >= maxVisitors {
		clear(l.visitors)
	}
}

// forwardedVisitor is the address the host's front end appended to X-Forwarded-For. Anything before it came
// from the client and could be made up. Use it only behind a front end that appends that address.
func forwardedVisitor(r *http.Request) string {
	if values := r.Header.Values("X-Forwarded-For"); len(values) > 0 {
		last := values[len(values)-1]
		return strings.TrimSpace(last[strings.LastIndexByte(last, ',')+1:])
	}
	host, _, _ := net.SplitHostPort(r.RemoteAddr)
	return host
}

func limitRequests(next http.Handler) http.Handler {
	total := &limiter{rate: 1000, burst: 200}
	join := &limiter{rate: 20, burst: 40}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		now := time.Now()
		joining := r.URL.Path == "/login" || r.URL.Path == "/v1/pairing"
		if !total.allow("", now) || joining && !join.allow(forwardedVisitor(r), now) {
			w.Header().Set("Retry-After", "1")
			http.Error(w, "Too many requests", http.StatusTooManyRequests)
			return
		}
		next.ServeHTTP(w, r)
	})
}
