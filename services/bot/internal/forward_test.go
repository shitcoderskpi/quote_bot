// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

package bot

import (
	"testing"

	"github.com/PaulSonOfLars/gotgbot/v2"
)

// testResolver builds a resolver whose Telegram calls are stubbed out.
func testResolver() *forwardResolver {
	return &forwardResolver{
		chats:      map[int64]*gotgbot.ChatFullInfo{},
		avatars:    map[int64][]byte{},
		userAvatar: func(int64) []byte { return nil },
		chatInfo: func(chatID int64) (*gotgbot.ChatFullInfo, error) {
			return &gotgbot.ChatFullInfo{Id: chatID, AccentColorId: 2}, nil
		},
		download: func(string) []byte { return nil },
	}
}

func TestDisplayName(t *testing.T) {
	tests := []struct {
		name string
		user gotgbot.User
		want string
	}{
		{"first and last", gotgbot.User{FirstName: "Ada", LastName: "Lovelace"}, "Ada Lovelace"},
		{"first only", gotgbot.User{FirstName: "Ada"}, "Ada"},
		{"username fallback", gotgbot.User{Username: "ada"}, "ada"},
		{"empty", gotgbot.User{}, ""},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if got := displayName(tt.user); got != tt.want {
				t.Fatalf("displayName() = %q, want %q", got, tt.want)
			}
		})
	}
}

func TestForwardOriginUser(t *testing.T) {
	r := testResolver()
	msg := gotgbot.Message{
		ForwardOrigin: gotgbot.MessageOriginUser{
			SenderUser: gotgbot.User{Id: 42, FirstName: "Ada", LastName: "Lovelace"},
		},
	}

	origin := r.origin(msg)
	if origin == nil {
		t.Fatal("origin() = nil, want an origin")
	}
	if origin.GetHidden() {
		t.Error("hidden = true, want false for a known user")
	}
	if got := origin.GetAuthor().GetUsername(); got != "Ada Lovelace" {
		t.Errorf("username = %q, want %q", got, "Ada Lovelace")
	}
	if got := origin.GetAuthor().GetColorIndex(); got != 0 {
		t.Errorf("color index = %d, want %d", got, 42%7)
	}
}

func TestForwardOriginHiddenUser(t *testing.T) {
	r := testResolver()
	msg := gotgbot.Message{
		ForwardOrigin: gotgbot.MessageOriginHiddenUser{SenderUserName: "Anonymous"},
	}

	origin := r.origin(msg)
	if origin == nil {
		t.Fatal("origin() = nil, want an origin")
	}
	if !origin.GetHidden() {
		t.Error("hidden = false, want true for a hidden user")
	}
	if got := origin.GetAuthor().GetUsername(); got != "Anonymous" {
		t.Errorf("username = %q, want %q", got, "Anonymous")
	}
	if len(origin.GetAuthor().GetImage()) != 0 {
		t.Error("image is set, want no avatar for a hidden user")
	}
}

func TestForwardOriginChannelWithSignature(t *testing.T) {
	r := testResolver()
	msg := gotgbot.Message{
		ForwardOrigin: gotgbot.MessageOriginChannel{
			Chat:            gotgbot.Chat{Id: -100, Title: "Some Channel"},
			AuthorSignature: "Post Author",
		},
	}

	origin := r.origin(msg)
	if origin == nil {
		t.Fatal("origin() = nil, want an origin")
	}
	if origin.GetHidden() {
		t.Error("hidden = true, want false for a channel")
	}
	if got := origin.GetAuthor().GetUsername(); got != "Some Channel (Post Author)" {
		t.Errorf("username = %q, want %q", got, "Some Channel (Post Author)")
	}
}

func TestForwardOriginNone(t *testing.T) {
	r := testResolver()
	if origin := r.origin(gotgbot.Message{}); origin != nil {
		t.Fatalf("origin() = %v, want nil for a message that was not forwarded", origin)
	}
}

func TestChatColorIndex(t *testing.T) {
	tests := []struct {
		name string
		info gotgbot.ChatFullInfo
		want int32
	}{
		{"accent color", gotgbot.ChatFullInfo{Id: 7, AccentColorId: 3}, 3},
		{"accent color zero", gotgbot.ChatFullInfo{Id: 7, AccentColorId: 0}, 0},
		{"unset accent color", gotgbot.ChatFullInfo{Id: 7, AccentColorId: -1}, 0},
		{"out of range accent color", gotgbot.ChatFullInfo{Id: 8, AccentColorId: 9}, 1},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if got := chatColorIndex(&tt.info); got != tt.want {
				t.Fatalf("chatColorIndex() = %d, want %d", got, tt.want)
			}
		})
	}
}
