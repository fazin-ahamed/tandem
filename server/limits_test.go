// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"net/http"
	"net/http/httptest"
	"testing"
	"time"
)

func TestLimiterRefillsOverTime(t *testing.T) {
	l := &limiter{rate: 20, burst: 40}
	start := time.Unix(1_000, 0)
	allowed := 0
	for range 100 {
		if l.allow("a", start) {
			allowed++
		}
	}
	if allowed != 40 {
		t.Fatalf("burst allowed %d", allowed)
	}
	later := start.Add(500 * time.Millisecond) // ten more at 20 a second
	for range 100 {
		if l.allow("a", later) {
			allowed++
		}
	}
	if allowed != 50 {
		t.Fatalf("after half a second %d", allowed)
	}
	if !l.allow("b", later) {
		t.Fatal("one visitor's limit applied to another")
	}
}

func TestSignInLimitPerVisitor(t *testing.T) {
	handler := limitRequests(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(http.StatusNoContent) }))
	send := func(path, forwarded string) int {
		request := httptest.NewRequest(http.MethodGet, path, nil)
		request.Header.Set("X-Forwarded-For", forwarded)
		response := httptest.NewRecorder()
		handler.ServeHTTP(response, request)
		return response.Code
	}
	allowed := 0
	for i := range 80 {
		// a different made-up address each time; the front end appends the real one last
		if send("/login", "203.0.113."+string(rune('0'+i%10))+", 198.51.100.7") == http.StatusNoContent {
			allowed++
		}
	}
	if allowed < 40 || allowed > 45 {
		t.Fatalf("flooding visitor got %d of 80", allowed)
	}
	if send("/login", "198.51.100.7, 192.0.2.9") != http.StatusNoContent {
		t.Fatal("another visitor was limited")
	}
	if send("/healthz", "198.51.100.7") != http.StatusNoContent {
		t.Fatal("the sign-in limit applied to other pages")
	}
}
