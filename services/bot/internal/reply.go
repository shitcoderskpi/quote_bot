// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

package bot

import (
	"bot/pb"

	"github.com/PaulSonOfLars/gotgbot/v2"
)

func resolveReplyQuote(forwards *forwardResolver, m *gotgbot.Message) *pb.ReplyQuote {
	replyAuthor := func() *pb.Author {
		if m.ReplyToMessage != nil {
			if from := m.ReplyToMessage.From; from != nil {
				if name := displayName(*from); name != "" {
					return &pb.Author{
						Username:   name,
						ColorIndex: int32(from.Id % 7),
					}
				}
			}
			if m.ReplyToMessage.SenderChat != nil {
				if fo := forwards.chatOrigin(*m.ReplyToMessage.SenderChat, m.ReplyToMessage.AuthorSignature); fo != nil {
					fo.Author.Image = nil
					return fo.Author
				}
			}
		}
		if m.ExternalReply != nil {
			if fo := forwards.originFrom(m.ExternalReply.Origin); fo != nil {
				fo.Author.Image = nil
				return fo.Author
			}
		}
		return nil
	}

	if m.Quote != nil && m.Quote.Text != "" {
        return &pb.ReplyQuote{
            Author:   replyAuthor(),
            Content:  m.Quote.Text,
            Entities: convertEntities(m.Quote.Text, m.Quote.Entities),
            IsQuote:  true,
        }
    }

	if m.ReplyToMessage != nil {
		if rText, rEnts := messageText(m.ReplyToMessage); rText != "" {
			return &pb.ReplyQuote{
				Author:   replyAuthor(),
				Content:  rText,
				Entities: convertEntities(rText, rEnts),
				IsQuote: false,
			}
		}
	}

	return nil
}
