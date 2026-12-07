// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

package bot

import (
	"testing"
	"time"
)

func TestBoundedCacheExpiresEntries(t *testing.T) {
	cache := newBoundedCache[string, int](2, 5*time.Millisecond)
	cache.put("key", 42)
	if value, ok := cache.get("key"); !ok || value != 42 {
		t.Fatalf("get() = %d, %v; want 42, true", value, ok)
	}
	time.Sleep(10 * time.Millisecond)
	if _, ok := cache.get("key"); ok {
		t.Fatal("entry did not expire")
	}
}

func TestBoundedCacheEvictsLeastRecentlyUsed(t *testing.T) {
	cache := newBoundedCache[string, int](2, time.Minute)
	cache.put("a", 1)
	cache.put("b", 2)
	if _, ok := cache.get("a"); !ok {
		t.Fatal("expected a to be cached")
	}
	cache.put("c", 3)
	if _, ok := cache.get("b"); ok {
		t.Fatal("least recently used entry was not evicted")
	}
	if _, ok := cache.get("a"); !ok {
		t.Fatal("recently used entry was evicted")
	}
	if _, ok := cache.get("c"); !ok {
		t.Fatal("new entry was not cached")
	}
}
