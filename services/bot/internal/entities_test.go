// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

package bot

import (
	"testing"

	"github.com/PaulSonOfLars/gotgbot/v2"
)

func TestConvertEntitiesKeepsLanguage(t *testing.T) {
	ents := convertEntities("fn main", []gotgbot.MessageEntity{
		{Type: "pre", Offset: 0, Length: 7, Language: "rust"},
	})
	if len(ents) != 1 {
		t.Fatalf("entities = %d, want 1", len(ents))
	}
	if got := ents[0].GetLanguage(); got != "rust" {
		t.Errorf("language = %q, want %q", got, "rust")
	}
}

func TestConvertEntitiesKeepsDateTime(t *testing.T) {
	ents := convertEntities("tomorrow", []gotgbot.MessageEntity{
		{Type: "date_time", Offset: 0, Length: 8},
	})
	if len(ents) != 1 {
		t.Fatalf("entities = %d, want 1", len(ents))
	}
	if got := ents[0].GetType(); got != "date_time" {
		t.Errorf("type = %q, want %q", got, "date_time")
	}
}

func TestConvertEntitiesConvertsUTF16Offsets(t *testing.T) {
	// "🌍" is one UTF-16 surrogate pair but four UTF-8 bytes, so the
	// following entity starts at byte 4, not at UTF-16 offset 2.
	ents := convertEntities("🌍 hi", []gotgbot.MessageEntity{
		{Type: "bold", Offset: 3, Length: 2},
	})
	if len(ents) != 1 {
		t.Fatalf("entities = %d, want 1", len(ents))
	}
	if got := ents[0].GetOffset(); got != 5 {
		t.Errorf("offset = %d, want 5", got)
	}
	if got := ents[0].GetLength(); got != 2 {
		t.Errorf("length = %d, want 2", got)
	}
}

func TestConvertEntitiesDropsUnsupported(t *testing.T) {
	ents := convertEntities("text", []gotgbot.MessageEntity{
		{Type: "not_a_real_entity", Offset: 0, Length: 4},
	})
	if len(ents) != 0 {
		t.Fatalf("entities = %v, want none", ents)
	}
}
