// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

package bot

import (
	"fmt"
	"log"
	"strings"

	"bot/pb"

	"github.com/PaulSonOfLars/gotgbot/v2"
)

// forwardResolver describes who forwarded messages were originally sent by,
// so the generator can render the "Forwarded from <name>" label.
//
// Telegram distinguishes four origins:
//   - user: the author is known, so the avatar and the peer color are used;
//   - hidden user: only the name is known, so no avatar is drawn and the name
//     is rendered with the regular weight;
//   - chat / channel: the message came from a group or a channel, optionally
//     signed by the post author.
//
// The results are cached, as a quote usually holds several messages forwarded
// from the same person or channel.
type forwardResolver struct {
	chats   map[int64]*gotgbot.ChatFullInfo
	avatars map[int64][]byte

	// Hooks, so the resolution can be tested without talking to Telegram.
	userAvatar func(userID int64) []byte
	chatInfo   func(chatID int64) (*gotgbot.ChatFullInfo, error)
	download   func(fileID string) []byte
}

func newForwardResolver(b *gotgbot.Bot) *forwardResolver {
	return &forwardResolver{
		chats:      map[int64]*gotgbot.ChatFullInfo{},
		avatars:    map[int64][]byte{},
		userAvatar: func(userID int64) []byte { return userAvatar(b, userID) },
		chatInfo:   func(chatID int64) (*gotgbot.ChatFullInfo, error) { return cachedChatInfo(b, chatID) },
		download:   func(fileID string) []byte { return downloadFile(b, fileID) },
	}
}

// origin returns the origin of a forwarded message, or nil when not forwarded.
func (r *forwardResolver) origin(m gotgbot.Message) *pb.ForwardOrigin {
	return r.originFrom(m.ForwardOrigin)
}

// originFrom resolves any gotgbot.MessageOrigin (used for both ForwardOrigin
// and ExternalReply.Origin).
func (r *forwardResolver) originFrom(origin gotgbot.MessageOrigin) *pb.ForwardOrigin {
	switch o := origin.(type) {
	case gotgbot.MessageOriginUser:
		name := displayName(o.SenderUser)
		if name == "" {
			return nil
		}
		return &pb.ForwardOrigin{
			Author: &pb.Author{
				Username:   name,
				ColorIndex: int32(o.SenderUser.Id % 7),
				Image:      r.avatar(o.SenderUser.Id),
			},
		}
	case gotgbot.MessageOriginHiddenUser:
		name := strings.TrimSpace(o.SenderUserName)
		if name == "" {
			return nil
		}
		return &pb.ForwardOrigin{
			Author: &pb.Author{Username: name},
			Hidden: true,
		}
	case gotgbot.MessageOriginChat:
		return r.chatOrigin(o.SenderChat, o.AuthorSignature)
	case gotgbot.MessageOriginChannel:
		return r.chatOrigin(o.Chat, o.AuthorSignature)
	}
	return nil
}

// chatOrigin builds the origin of a message forwarded from a group or a
// channel. The chat title is used as the name, with the post author appended
// like Telegram does ("Channel (Author)").
func (r *forwardResolver) chatOrigin(chat gotgbot.Chat, signature string) *pb.ForwardOrigin {
	name := strings.TrimSpace(chat.Title)
	if name == "" {
		return nil
	}
	if sig := strings.TrimSpace(signature); sig != "" {
		name = fmt.Sprintf("%s (%s)", name, sig)
	}

	author := &pb.Author{Username: name}
	if info := r.info(chat.Id); info != nil {
		author.ColorIndex = chatColorIndex(info)
		author.Image = r.chatAvatar(info)
	} else {
		author.ColorIndex = int32(chat.Id % 7)
	}
	return &pb.ForwardOrigin{Author: author}
}

// info fetches the full information of a chat: its accent color and its
// photo are not part of the chat object carried by a forward origin.
func (r *forwardResolver) info(chatID int64) *gotgbot.ChatFullInfo {
	if info, ok := r.chats[chatID]; ok {
		return info
	}
	info, err := r.chatInfo(chatID)
	if err != nil {
		log.Printf("Failed to get chat %d: %v", chatID, err)
		r.chats[chatID] = nil
		return nil
	}
	r.chats[chatID] = info
	return info
}

// avatar returns the avatar of a user, downloading it at most once.
func (r *forwardResolver) avatar(userID int64) []byte {
	if avatar, ok := r.avatars[userID]; ok {
		return avatar
	}
	avatar := r.userAvatar(userID)
	r.avatars[userID] = avatar
	return avatar
}

// chatAvatar returns the avatar of a chat. Channels and groups are not
// reachable through getUserProfilePhotos, so their photo comes from the chat
// information itself.
func (r *forwardResolver) chatAvatar(info *gotgbot.ChatFullInfo) []byte {
	if info.Photo == nil {
		return nil
	}
	fileID := info.Photo.SmallFileId
	if fileID == "" {
		fileID = info.Photo.BigFileId
	}
	if fileID == "" {
		return nil
	}
	return r.download(fileID)
}

// displayName returns the name of a user as Telegram shows it.
func displayName(u gotgbot.User) string {
	if name := strings.TrimSpace(strings.TrimSpace(u.FirstName) + " " + strings.TrimSpace(u.LastName)); name != "" {
		return name
	}
	if first := strings.TrimSpace(u.FirstName); first != "" {
		return first
	}
	return strings.TrimSpace(u.Username)
}

// chatColorIndex returns the peer color index of a chat: Telegram's accent
// color when the chat has one, a stable fallback derived from its id
// otherwise.
func chatColorIndex(info *gotgbot.ChatFullInfo) int32 {
	if info.AccentColorId >= 0 && info.AccentColorId < 7 {
		return int32(info.AccentColorId)
	}
	return int32(info.Id % 7)
}
