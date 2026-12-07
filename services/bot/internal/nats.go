// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

package bot

import (
	"context"
	"fmt"
	"sync"
	"time"

	"github.com/nats-io/nats.go"
	"github.com/nats-io/nats.go/jetstream"
)

type Queue interface {
	Enqueue(ctx context.Context, name string, data []byte, msgID string) error
	Dequeue(ctx context.Context, name string) ([]byte, error)
	Close()
}

type NatsQueue struct {
	js        jetstream.JetStream
	mu        sync.Mutex
	streams   map[string]jetstream.Stream
	consumers map[string]jetstream.Consumer
}

const (
	streamMaxAge  = 10 * time.Minute
	streamMaxMsgs = 100_000
	streamMaxSize = 256 * 1024 * 1024
)

func NewNatsQueue(url string) (*NatsQueue, error) {
	nc, err := nats.Connect(url)
	if err != nil {
		return nil, err
	}

	js, err := jetstream.New(nc)
	if err != nil {
		nc.Close()
		return nil, err
	}

	return &NatsQueue{
		js:        js,
		streams:   make(map[string]jetstream.Stream),
		consumers: make(map[string]jetstream.Consumer),
	}, nil
}

func (q *NatsQueue) ensureStream(ctx context.Context, name string) (jetstream.Stream, error) {
	q.mu.Lock()
	defer q.mu.Unlock()

	if stream, ok := q.streams[name]; ok {
		return stream, nil
	}

	stream, err := q.js.CreateOrUpdateStream(ctx, jetstream.StreamConfig{
		Name:        name,
		Subjects:    []string{name},
		MaxAge:      streamMaxAge,
		MaxMsgs:     streamMaxMsgs,
		MaxBytes:    streamMaxSize,
		Discard:     jetstream.DiscardOld,
		Storage:     jetstream.FileStorage,
		Duplicates:  2 * time.Minute,
		Description: fmt.Sprintf("Bounded quote work queue %q", name),
	})
	if err != nil {
		return nil, err
	}
	q.streams[name] = stream
	return stream, nil
}

func (q *NatsQueue) ensureConsumer(ctx context.Context, name string) (jetstream.Consumer, error) {
	q.mu.Lock()
	consumer, ok := q.consumers[name]
	q.mu.Unlock()
	if ok {
		return consumer, nil
	}

	stream, err := q.ensureStream(ctx, name)
	if err != nil {
		return nil, err
	}
	consumer, err = stream.CreateOrUpdateConsumer(ctx, jetstream.ConsumerConfig{
		Durable:       fmt.Sprintf("generator-consumer-%s", name),
		AckPolicy:     jetstream.AckExplicitPolicy,
		AckWait:       2 * time.Minute,
		MaxAckPending: 1_000,
		MaxDeliver:    5,
	})
	if err != nil {
		return nil, err
	}

	q.mu.Lock()
	q.consumers[name] = consumer
	q.mu.Unlock()
	return consumer, nil
}

func (q *NatsQueue) Dequeue(ctx context.Context, name string) ([]byte, error) {
	consumer, err := q.ensureConsumer(ctx, name)
	if err != nil {
		return nil, err
	}

	msgs, err := consumer.Fetch(1)
	if err != nil {
		return nil, err
	}

	for msg := range msgs.Messages() {
		if err := msg.Ack(); err != nil {
			return nil, err
		}
		return msg.Data(), nil
	}

	if err := msgs.Error(); err != nil {
		return nil, err
	}

	return nil, nil
}

func (q *NatsQueue) Enqueue(ctx context.Context, name string, data []byte, msgID string) error {
	if _, err := q.ensureStream(ctx, name); err != nil {
		return err
	}

	if msgID == "" {
		_, err := q.js.Publish(ctx, name, data)
		return err
	}
	_, err := q.js.Publish(ctx, name, data, jetstream.WithMsgID(msgID))
	return err
}

func (q *NatsQueue) Close() {
	q.js.Conn().Close()
}
