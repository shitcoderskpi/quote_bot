// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

package bot

import (
	"container/list"
	"sync"
	"time"
)

type boundedCache[K comparable, V any] struct {
	mu    sync.Mutex
	max   int
	ttl   time.Duration
	items map[K]*list.Element
	order *list.List
}

type cacheEntry[K comparable, V any] struct {
	key     K
	value   V
	expires time.Time
}

func newBoundedCache[K comparable, V any](max int, ttl time.Duration) *boundedCache[K, V] {
	if max < 1 {
		max = 1
	}
	return &boundedCache[K, V]{
		max:   max,
		ttl:   ttl,
		items: make(map[K]*list.Element),
		order: list.New(),
	}
}

func (c *boundedCache[K, V]) get(key K) (V, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()

	elem, ok := c.items[key]
	if !ok {
		var zero V
		return zero, false
	}
	entry := elem.Value.(*cacheEntry[K, V])
	if !entry.expires.IsZero() && time.Now().After(entry.expires) {
		c.removeElement(elem)
		var zero V
		return zero, false
	}
	c.order.MoveToFront(elem)
	return entry.value, true
}

func (c *boundedCache[K, V]) put(key K, value V) {
	c.mu.Lock()
	defer c.mu.Unlock()

	expires := time.Time{}
	if c.ttl > 0 {
		expires = time.Now().Add(c.ttl)
	}
	if elem, ok := c.items[key]; ok {
		entry := elem.Value.(*cacheEntry[K, V])
		entry.value = value
		entry.expires = expires
		c.order.MoveToFront(elem)
		return
	}

	elem := c.order.PushFront(&cacheEntry[K, V]{key: key, value: value, expires: expires})
	c.items[key] = elem
	for c.order.Len() > c.max {
		oldest := c.order.Back()
		if oldest == nil {
			break
		}
		c.removeElement(oldest)
	}
}

// removeElement requires c.mu to be held.
func (c *boundedCache[K, V]) removeElement(elem *list.Element) {
	entry := elem.Value.(*cacheEntry[K, V])
	delete(c.items, entry.key)
	c.order.Remove(elem)
}
