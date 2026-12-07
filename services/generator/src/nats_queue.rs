// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;
use std::time::Duration;
use async_nats::jetstream::context::CreateStreamError;
use async_nats::jetstream::message::Acker;
use async_nats::jetstream::{self, consumer::PullConsumer, consumer::pull::Config as PullConsumerConfig, stream::Config as StreamConfig};
use async_nats::{ConnectError, Subject};
use async_nats::jetstream::stream::Stream;
use futures_util::StreamExt;
use prost::bytes::Bytes;

pub struct IncomingJob {
    pub payload: Bytes,
    pub req_id: String,
    pub acker: Acker,
}

pub struct NatsQueue {
    js: jetstream::Context,
    subjects: HashMap<String, Subject>,
    consumers: HashMap<String, PullConsumer>,
}

impl NatsQueue {
    pub async fn connect(url: &str) -> Result<Self, ConnectError> {
        let client = async_nats::connect(url).await?;
        let js = jetstream::new(client);
        Ok(Self {
            js,
            subjects: HashMap::new(),
            consumers: HashMap::new(),
        })
    }

    async fn ensure_stream(&self, queue: &str) -> Result<Stream, CreateStreamError> {
        self.js
            .get_or_create_stream(StreamConfig {
                name: queue.to_string(),
                subjects: vec![queue.to_string()],
                max_messages: 10_000,
                max_bytes: 256 * 1024 * 1024,
                max_age: Duration::from_secs(10 * 60),
                discard: jetstream::stream::DiscardPolicy::Old,
                storage: jetstream::stream::StorageType::File,
                ..Default::default()
            })
            .await
    }

    pub async fn dequeue(&mut self, queue: &str) -> Result<Option<IncomingJob>, Box<dyn std::error::Error + Send + Sync>> {
        Ok(self.dequeue_batch(queue, 1).await?.into_iter().next())
    }

    /// Fetches up to `max` currently available messages. `fetch()` uses
    /// no-wait semantics, so this returns a partial batch instead of waiting
    /// for the queue to fill. Messages are not acknowledged here.
    pub async fn dequeue_batch(
        &mut self,
        queue: &str,
        max: usize,
    ) -> Result<Vec<IncomingJob>, Box<dyn std::error::Error + Send + Sync>> {
        if !self.consumers.contains_key(queue) {
            let stream = self.ensure_stream(queue).await?;
            let name = format!("generator-consumer-{}", queue);
            let consumer: PullConsumer = stream
                .get_or_create_consumer(
                    &name,
                    PullConsumerConfig {
                        durable_name: Some(name.clone()),
                        ack_policy: jetstream::consumer::AckPolicy::Explicit,
                        ack_wait: Duration::from_secs(120),
                        max_ack_pending: 1_000,
                        max_deliver: 5,
                        ..Default::default()
                    },
                )
                .await?;
            self.consumers.insert(queue.to_owned(), consumer);
        }
        let consumer = &self.consumers[queue];

        let max = max.max(1);
        let mut messages = consumer.fetch().max_messages(max).messages().await?;
        let mut payloads = Vec::with_capacity(max);
        while let Some(msg_res) = messages.next().await {
            let msg = msg_res?;
            let (message, acker) = msg.split();
            let req_id = message
                .headers
                .as_ref()
                .and_then(|headers| headers.get(async_nats::header::NATS_MESSAGE_ID))
                .map(|value| value.as_str().to_owned())
                .unwrap_or_default();
            payloads.push(IncomingJob { payload: message.payload, req_id, acker });
        }
        Ok(payloads)
    }

    pub async fn enqueue(&mut self, queue: &str, payload: Bytes) -> Result<(), Box<dyn std::error::Error>> {
        let subject = self.publish_subject(queue).await?;
        self.js.publish(subject, payload).await?;
        Ok(())
    }

    /// Publishes a batch over one resolved subject, issuing every publish
    /// before awaiting the acknowledgements. Results stay aligned with input.
    pub async fn enqueue_batch(
        &mut self,
        queue: &str,
        payloads: &[Bytes],
    ) -> Vec<Result<(), Box<dyn std::error::Error>>> {
        let subject = match self.publish_subject(queue).await {
            Ok(subject) => subject,
            Err(e) => {
                let err = e.to_string();
                return payloads
                    .iter()
                    .map(|_| Err(Box::new(std::io::Error::other(err.clone())) as Box<dyn std::error::Error>))
                    .collect();
            }
        };

        let mut results: Vec<Option<Result<(), Box<dyn std::error::Error>>>> =
            (0..payloads.len()).map(|_| None).collect();
        let mut pending = Vec::with_capacity(payloads.len());

        for (i, payload) in payloads.iter().enumerate() {
            match self.js.publish(subject.clone(), payload.clone()).await {
                Ok(ack) => pending.push((i, ack)),
                Err(e) => results[i] = Some(Err(Box::new(e))),
            }
        }
        for (i, ack) in pending {
            results[i] = Some(match ack.await {
                Ok(_) => Ok(()),
                Err(e) => Err(Box::new(e)),
            });
        }

        results
            .into_iter()
            .map(|result| {
                result.unwrap_or_else(|| Err(std::io::Error::other("publish did not complete").into()))
            })
            .collect()
    }

    async fn publish_subject(&mut self, queue: &str) -> Result<Subject, CreateStreamError> {
        match self.subjects.get(queue) {
            Some(subject) => Ok(subject.clone()),
            None => {
                self.ensure_stream(queue).await?;
                let subject = Subject::from(queue);
                self.subjects.insert(queue.to_owned(), subject.clone());
                Ok(subject)
            }
        }
    }
}