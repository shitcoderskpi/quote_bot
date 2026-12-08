// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

package bot

import (
	"testing"

	"github.com/PaulSonOfLars/gotgbot/v2"
)

func TestReplyQuoteFromTelegramQuote(t *testing.T) {
	r := testResolver()
	msg := gotgbot.Message{
		Quote: &gotgbot.TextQuote{
			Text: "quoted text",
			Entities: []gotgbot.MessageEntity{
				{Type: "bold", Offset: 0, Length: 6},
			},
		},
	}

	quote := resolveReplyQuote(r, &msg)
	if quote == nil {
		t.Fatal("resolveReplyQuote() = nil, want a reply quote")
	}
	if got := quote.GetContent(); got != "quoted text" {
		t.Errorf("content = %q, want %q", got, "quoted text")
	}
	ents := quote.GetEntities()
	if len(ents) != 1 {
		t.Fatalf("entities = %d, want 1", len(ents))
	}
	if got := ents[0].GetType(); got != "bold" {
		t.Errorf("entity type = %q, want %q", got, "bold")
	}
	if quote.GetAuthor() != nil {
		t.Error("author is set, want nil when only the text is known")
	}
}

func TestReplyQuoteFromUser(t *testing.T) {
	r := testResolver()
	msg := gotgbot.Message{
		ReplyToMessage: &gotgbot.Message{
			From: &gotgbot.User{Id: 42, FirstName: "Ada", LastName: "Lovelace"},
			Text: "original message",
		},
	}

	quote := resolveReplyQuote(r, &msg)
	if quote == nil {
		t.Fatal("resolveReplyQuote() = nil, want a reply quote")
	}
	author := quote.GetAuthor()
	if author == nil {
		t.Fatal("author = nil, want the replying user")
	}
	if got := author.GetUsername(); got != "Ada Lovelace" {
		t.Errorf("author = %q, want %q", got, "Ada Lovelace")
	}
	if got := author.GetColorIndex(); got != 42%7 {
		t.Errorf("color index = %d, want %d", got, 42%7)
	}
}

func TestReplyQuoteFromSenderChat(t *testing.T) {
	r := testResolver()
	chat := gotgbot.Chat{Id: -100, Title: "Some Channel"}
	msg := gotgbot.Message{
		ReplyToMessage: &gotgbot.Message{
			SenderChat: &chat,
			Text:       "original message",
			Entities: []gotgbot.MessageEntity{
				{Type: "italic", Offset: 0, Length: 8},
			},
		},
	}

	quote := resolveReplyQuote(r, &msg)
	if quote == nil {
		t.Fatal("resolveReplyQuote() = nil, want a reply quote")
	}
	if got := quote.GetContent(); got != "original message" {
		t.Errorf("content = %q, want %q", got, "original message")
	}
	author := quote.GetAuthor()
	if author == nil {
		t.Fatal("author = nil, want the sender chat")
	}
	if got := author.GetUsername(); got != "Some Channel" {
		t.Errorf("author = %q, want %q", got, "Some Channel")
	}
	// The reply header is text-only, so no avatar is carried.
	if len(author.GetImage()) != 0 {
		t.Error("author image is set, want no avatar in a reply quote")
	}
}

func TestReplyQuoteNone(t *testing.T) {
	r := testResolver()
	if quote := resolveReplyQuote(r, &gotgbot.Message{}); quote != nil {
		t.Fatalf("resolveReplyQuote() = %v, want nil without a reply", quote)
	}
}
