package main

import (
	"bytes"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
)

const (
	maxFrame            = 131072
	maxBody             = 4 << 20
	maxChannels         = 32
	maxQueued           = 10000
	frameMethod    byte = 1
	frameHeader    byte = 2
	frameBody      byte = 3
	frameHeartbeat byte = 8
	frameEnd       byte = 0xCE
)

var protocolHeader = []byte{'A', 'M', 'Q', 'P', 0, 0, 9, 1}

type frame struct {
	typ     byte
	channel uint16
	body    []byte
}

func readFrame(r io.Reader) (frame, error) {
	var hdr [7]byte
	if _, err := io.ReadFull(r, hdr[:]); err != nil {
		return frame{}, err
	}
	typ := hdr[0]
	size := binary.BigEndian.Uint32(hdr[3:])
	if size > maxFrame-8 {
		return frame{}, fmt.Errorf("frame payload too large: %d", size)
	}
	if typ != frameMethod && typ != frameHeader && typ != frameBody && typ != frameHeartbeat {
		return frame{}, errors.New("unknown frame type")
	}
	payload := make([]byte, int(size)+1)
	if _, err := io.ReadFull(r, payload); err != nil {
		return frame{}, err
	}
	if payload[len(payload)-1] != frameEnd {
		return frame{}, errors.New("bad AMQP frame end")
	}
	ch := binary.BigEndian.Uint16(hdr[1:3])
	if typ == frameHeartbeat && (ch != 0 || size != 0) {
		return frame{}, errors.New("invalid heartbeat frame")
	}
	return frame{typ: typ, channel: ch, body: payload[:len(payload)-1]}, nil
}

func writeAll(w io.Writer, b []byte) error {
	for len(b) > 0 {
		n, err := w.Write(b)
		if err != nil {
			return err
		}
		if n <= 0 {
			return io.ErrShortWrite
		}
		b = b[n:]
	}
	return nil
}

func writeFrame(w io.Writer, f frame) error {
	if len(f.body) > maxFrame-8 {
		return errors.New("frame too large")
	}
	var header [7]byte
	header[0] = f.typ
	binary.BigEndian.PutUint16(header[1:3], f.channel)
	binary.BigEndian.PutUint32(header[3:7], uint32(len(f.body)))
	if err := writeAll(w, header[:]); err != nil {
		return err
	}
	if err := writeAll(w, f.body); err != nil {
		return err
	}
	return writeAll(w, []byte{frameEnd})
}

func method(class, op uint16, params []byte) []byte {
	result := make([]byte, 4, 4+len(params))
	binary.BigEndian.PutUint16(result[:2], class)
	binary.BigEndian.PutUint16(result[2:4], op)
	return append(result, params...)
}

func decodeMethod(p []byte) (uint16, uint16, []byte, error) {
	if len(p) < 4 {
		return 0, 0, nil, errors.New("short method")
	}
	return binary.BigEndian.Uint16(p[:2]), binary.BigEndian.Uint16(p[2:4]), p[4:], nil
}
func u16(v uint16) []byte { b := make([]byte, 2); binary.BigEndian.PutUint16(b, v); return b }
func u32(v uint32) []byte { b := make([]byte, 4); binary.BigEndian.PutUint32(b, v); return b }
func u64(v uint64) []byte { b := make([]byte, 8); binary.BigEndian.PutUint64(b, v); return b }
func short(v string) []byte {
	if len(v) > 255 {
		panic("shortstr too long")
	}
	return append([]byte{byte(len(v))}, []byte(v)...)
}
func long(v []byte) []byte { return append(u32(uint32(len(v))), v...) }
func tableEmpty() []byte   { return u32(0) }

type decoder struct{ r *bytes.Reader }

func parse(b []byte) *decoder     { return &decoder{r: bytes.NewReader(b)} }
func (d *decoder) remaining() int { return d.r.Len() }
func (d *decoder) bytes(n int) ([]byte, error) {
	if n < 0 || n > d.r.Len() {
		return nil, io.ErrUnexpectedEOF
	}
	b := make([]byte, n)
	_, err := io.ReadFull(d.r, b)
	return b, err
}
func (d *decoder) byte() (byte, error) { return d.r.ReadByte() }
func (d *decoder) uint16() (uint16, error) {
	b, e := d.bytes(2)
	if e != nil {
		return 0, e
	}
	return binary.BigEndian.Uint16(b), nil
}
func (d *decoder) uint32() (uint32, error) {
	b, e := d.bytes(4)
	if e != nil {
		return 0, e
	}
	return binary.BigEndian.Uint32(b), nil
}
func (d *decoder) uint64() (uint64, error) {
	b, e := d.bytes(8)
	if e != nil {
		return 0, e
	}
	return binary.BigEndian.Uint64(b), nil
}
func (d *decoder) short() (string, error) {
	n, e := d.byte()
	if e != nil {
		return "", e
	}
	b, e := d.bytes(int(n))
	return string(b), e
}
func (d *decoder) long() ([]byte, error) {
	n, e := d.uint32()
	if e != nil {
		return nil, e
	}
	if n > maxFrame {
		return nil, errors.New("oversized longstr")
	}
	return d.bytes(int(n))
}
func (d *decoder) table() ([]byte, error) { return d.long() }
