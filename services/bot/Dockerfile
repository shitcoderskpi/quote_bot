# Copyright 2026 The Quotehuna Authors
# SPDX-License-Identifier: Apache-2.0

FROM golang:1.27-alpine3.23 AS builder

WORKDIR /app

COPY go.mod go.sum ./
RUN go mod download

COPY . .
RUN CGO_ENABLED=0 GOOS=linux go build -a -installsuffix cgo -o bot ./cmd/bot

FROM alpine:3.23
RUN apk --no-cache add ca-certificates tzdata

WORKDIR /app
COPY --from=builder /app/bot .

CMD ["/app/bot"]
