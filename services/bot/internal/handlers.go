package bot

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"html"
	"io"
	"log"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"

	"bot/pb"

	"github.com/PaulSonOfLars/gotgbot/v2"
	"github.com/PaulSonOfLars/gotgbot/v2/ext"
	"github.com/google/uuid"
	"github.com/klauspost/compress/zstd"
	"google.golang.org/protobuf/proto"
)

var avatarClient = &http.Client{Timeout: 10 * time.Second}

// Metadata ties a generated result back to the Telegram message that asked for
// it. Results no longer carry chat/message ids, so req_id is the only lookup
// key available when a result comes back from the generator.
type Metadata struct {
	ID         string
	ChatID     int64
	MessageID  int64
	EnqueuedAt time.Time
	done       chan error
}

type metadataStore struct {
	mu    sync.Mutex
	items map[string]*Metadata
}

func newMetadataStore() *metadataStore {
	return &metadataStore{items: make(map[string]*Metadata)}
}

var requestMetadata = newMetadataStore()

func (s *metadataStore) add(m *Metadata) {
	s.mu.Lock()
	s.items[m.ID] = m
	s.mu.Unlock()
}

func (s *metadataStore) take(id string) (*Metadata, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	m, ok := s.items[id]
	if ok {
		delete(s.items, id)
	}
	return m, ok
}

func (s *metadataStore) remove(id string) {
	s.mu.Lock()
	delete(s.items, id)
	s.mu.Unlock()
}

type senderIndexer map[int64]uint32

const botAPIDataDir = "/data"

func readLocalFile(token, filePath string) ([]byte, bool) {
	p := filePath
	if !filepath.IsAbs(p) {
		p = filepath.Join(botAPIDataDir, token, filepath.Clean("/"+filePath))
	}
	data, err := os.ReadFile(p)
	if err != nil {
		log.Printf("avatar: read %q: %v", p, err)
		return nil, false
	}
	return data, true
}

func (s senderIndexer) of(userID int64) uint32 {
	if idx, ok := s[userID]; ok {
		return idx
	}
	idx := uint32(len(s))
	s[userID] = idx
	return idx
}

func startHandler(b *gotgbot.Bot, ctx *ext.Context) error {
	_, err := ctx.EffectiveMessage.Reply(b, fmt.Sprintf("Hello, <b>%s</b>!", html.EscapeString(ctx.EffectiveUser.FirstName)), &gotgbot.SendMessageOpts{ParseMode: "HTML"})
	return err
}

func optionalString(s string) *string {
	if s == "" {
		return nil
	}
	return new(s)
}

func optionalUint32(v *int) *uint32 {
	if v == nil {
		return nil
	}
	u := uint32(*v)
	return &u
}

func userAvatar(b *gotgbot.Bot, userID int64) []byte {
	photos, err := b.GetUserProfilePhotos(userID, &gotgbot.GetUserProfilePhotosOpts{Limit: 1})
	if err != nil {
		log.Printf("Failed to get profile photos for user %d: %v", userID, err)
		return nil
	}
	if photos.TotalCount == 0 || len(photos.Photos) == 0 || len(photos.Photos[0]) == 0 {
		log.Printf("User %d does not have any photos", userID)
		return nil
	}

	sizes := photos.Photos[0]
	file, err := b.GetFile(sizes[0].FileId, nil)
	if err != nil {
		log.Printf("Failed to get profile photo file for user %d: %v", userID, err)
		return nil
	}

	if data, ok := readLocalFile(b.Token, file.FilePath); ok {
		return data
	}
	log.Printf("avatar: local read failed for %q, trying HTTP", file.FilePath)

	resp, err := avatarClient.Get(file.URL(b, nil))
	if err != nil {
		log.Printf("Failed to download profile photo for user %d: %v", userID, err)
		return nil
	}
	defer func(Body io.ReadCloser) {
		if err := Body.Close(); err != nil {
			log.Printf("Failed to close response body reader: %v", err)
		}
	}(resp.Body)

	if resp.StatusCode != http.StatusOK {
		log.Printf("Failed to download profile photo for user %d: status %d", userID, resp.StatusCode)
		return nil
	}

	var avatar bytes.Buffer
	if _, err := io.Copy(&avatar, io.LimitReader(resp.Body, 5<<20)); err != nil {
		log.Printf("Failed to read profile photo for user %d: %v", userID, err)
		return nil
	}
	return avatar.Bytes()
}

func quoteHandler(queue Queue) func(b *gotgbot.Bot, ctx *ext.Context) error {
	return func(b *gotgbot.Bot, ctx *ext.Context) error {
		const maxQuoteMessages = 50
		msg := ctx.EffectiveMessage
		var dpi *int
		count := 1
		theme := "light"

		args := ctx.Args()
		if len(args) > 1 {
			for _, arg := range args[1:] {
				argLower := strings.ToLower(arg)
				switch {
				case argLower == "dark" || argLower == "light":
					theme = argLower
				case strings.HasPrefix(argLower, "x"):
					n, err := strconv.Atoi(argLower[1:])
					if err != nil || n < 1 {
						_, _ = msg.Reply(b, "Message count must look like `xN` e.g. `x3`.", nil)
						return nil
					}
					count = min(n, maxQuoteMessages)
				default:
					parsed, err := strconv.Atoi(argLower)
					if err != nil {
						_, _ = msg.Reply(b, "DPI must be an integer, or theme must be 'dark'/'light'.", nil)
						return nil
					}
					parsed = min(max(parsed, 72), 300)
					dpi = &parsed
				}
			}
		}

		reply := msg.ReplyToMessage
		if reply == nil {
			_, _ = msg.Reply(b, "Please specify a message for quote generation", nil)
			return nil
		}
		if reply.From == nil {
			_, _ = msg.Reply(b, "Can't quote messages without an author", nil)
			return nil
		}

		msgs, tags := quotedMessages(b, reply, count)

		userTag := map[int64]string{}
		for _, m := range msgs {
			if m.From != nil && tags[m.MessageId] != "" {
				userTag[m.From.Id] = tags[m.MessageId]
			}
		}

		cache := newSenderCache(b, reply.Chat.Id)
		var qmsgs []*pb.QuoteMessage
		var senderOf []*sender

		for _, m := range msgs {
			if m.From == nil {
				continue
			}
			text, ents := messageText(&m)
			if text == "" {
				continue
			}
			s := cache.get(m.From, userTag[m.From.Id])
			senderOf = append(senderOf, s)
			qmsgs = append(qmsgs, &pb.QuoteMessage{
				Author:   s.author,
				Content:  text,
				Entities: convertEntities(text, ents),
			})
		}
		if len(qmsgs) == 0 {
			_, _ = msg.Reply(b, "Nothing to quote: no text messages found.", nil)
			return nil
		}

		for i, qm := range qmsgs {
			if i+1 == len(qmsgs) || senderOf[i+1] != senderOf[i] {
				qm.Image = senderOf[i].avatar
			}
		}

		reqId, err := uuid.NewV7()
		if err != nil {
			log.Printf("Failed to generate request ID: %v", err)
			_, _ = msg.Reply(b, "Failed to create quote request", nil)
			return nil
		}
		meta := &Metadata{
			ID:         reqId.String(),
			ChatID:     reply.Chat.Id,
			MessageID:  reply.MessageId,
			EnqueuedAt: time.Now(),
			done:       make(chan error, 1),
		}
		requestMetadata.add(meta)
		defer requestMetadata.remove(meta.ID)

		quoteReq := &pb.QuoteRequest{
			ReqId:    meta.ID,
			Theme:    theme,
			Dpi:      optionalUint32(dpi),
			Messages: qmsgs,
		}

		pbData, err := proto.Marshal(quoteReq)
		if err != nil {
			log.Printf("Failed to marshal proto: %v", err)
			return err
		}

		encoder, err := zstd.NewWriter(nil, zstd.WithEncoderLevel(zstd.SpeedBestCompression))
		if err != nil {
			log.Printf("Failed to create zstd encoder: %v", err)
			return err
		}
		compressedData := encoder.EncodeAll(pbData, make([]byte, 0, len(pbData)))
		jobCtx, cancel := context.WithTimeout(context.Background(), time.Minute)
		defer cancel()

		err = queue.Enqueue(jobCtx, "generate:jobs", compressedData)
		if err != nil {
			log.Printf("Failed to enqueue job: %v", err)
			return err
		}

		select {
		case err := <-meta.done:
			if err != nil {
				log.Printf("Quote %s failed: %v", meta.ID, err)
			}
		case <-jobCtx.Done():
			if errors.Is(jobCtx.Err(), context.DeadlineExceeded) {
				_, _ = msg.Reply(b, "Quote generation timed out", nil)
			}
		}

		return nil
	}
}

func consumeResults(ctx context.Context, queue Queue, b *gotgbot.Bot, store *metadataStore) {
	decoder, err := zstd.NewReader(nil)
	if err != nil {
		log.Printf("Failed to create zstd decoder: %v", err)
		return
	}
	defer decoder.Close()

	for ctx.Err() == nil {
		resultData, err := queue.Dequeue(ctx, "generate:results")
		if err != nil {
			if ctx.Err() != nil {
				return
			}
			log.Printf("Failed to dequeue result: %v", err)
			time.Sleep(100 * time.Millisecond)
			continue
		}
		if len(resultData) == 0 {
			time.Sleep(10 * time.Millisecond)
			continue
		}

		decompressedData, err := decoder.DecodeAll(resultData, nil)
		if err != nil {
			log.Printf("Failed to decompress result: %v", err)
			continue
		}

		var resultImg pb.ResultImage
		if err := proto.Unmarshal(decompressedData, &resultImg); err != nil {
			log.Printf("Failed to unmarshal result: %v", err)
			continue
		}

		meta, ok := store.take(resultImg.ReqId)
		if !ok {
			if resultImg.ReqId == "" {
				log.Printf("empty req_id: %d unknown-field bytes, %d payload bytes",
					len(resultImg.ProtoReflect().GetUnknown()), len(decompressedData))
			} else {
				log.Printf("Dropping result for unknown or expired req_id %q", resultImg.ReqId)
			}
			continue
		}

		queueRT := time.Since(meta.EnqueuedAt)
		t0 := time.Now()
		err = deliverResult(b, meta, &resultImg)
		log.Printf("\x1b[37;41mTTR: queue+generate %v, telegram send %v \x1b[0m", queueRT, time.Since(t0))
		meta.done <- err
	}
}

func deliverResult(b *gotgbot.Bot, meta *Metadata, resultImg *pb.ResultImage) error {
	reply := &gotgbot.ReplyParameters{MessageId: meta.MessageID}
	switch outcome := resultImg.Outcome.(type) {
	case *pb.ResultImage_Image:
		_, err := b.SendSticker(meta.ChatID, gotgbot.InputFileByReader("quote.webp", bytes.NewReader(outcome.Image)),
			&gotgbot.SendStickerOpts{
				ReplyParameters: reply,
			})
		if err != nil {
			log.Printf("Failed to send sticker: %v", err)
		}
		return err
	case *pb.ResultImage_Error:
		_, err := b.SendMessage(meta.ChatID, fmt.Sprintf("Quote generation failed: %s", outcome.Error),
			&gotgbot.SendMessageOpts{
				ReplyParameters: reply,
			})
		if err != nil {
			log.Printf("Failed to send error message: %v", err)
		}
		return err
	default:
		return fmt.Errorf("result for %s has no outcome", resultImg.ReqId)
	}
}
