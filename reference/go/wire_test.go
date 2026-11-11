package main

import (
	"bytes"
	"encoding/binary"
	"testing"
)

func TestFrameRoundTrip(t *testing.T) {
	f := frame{typ: frameMethod, channel: 7, body: method(20, 10, short(""))}
	var b bytes.Buffer
	if err := writeFrame(&b, f); err != nil {
		t.Fatal(err)
	}
	got, err := readFrame(&b)
	if err != nil {
		t.Fatal(err)
	}
	if got.typ != f.typ || got.channel != f.channel || !bytes.Equal(got.body, f.body) {
		t.Fatal("frame round trip differs")
	}
}
func TestFrameCorruptionAndOversize(t *testing.T) {
	var b bytes.Buffer
	_ = writeFrame(&b, frame{typ: frameMethod, channel: 1, body: method(20, 10, nil)})
	p := append([]byte(nil), b.Bytes()...)
	p[len(p)-1] = 0
	if _, err := readFrame(bytes.NewReader(p)); err == nil {
		t.Fatal("accepted corrupt terminator")
	}
	p = append([]byte(nil), b.Bytes()...)
	binary.BigEndian.PutUint32(p[3:7], maxFrame)
	if _, err := readFrame(bytes.NewReader(p)); err == nil {
		t.Fatal("accepted huge declared frame")
	}
}
func TestShortDecoderBounds(t *testing.T) {
	if _, err := parse([]byte{255, 1}).short(); err == nil {
		t.Fatal("accepted truncated shortstr")
	}
	if _, err := parse([]byte{0, 0, 255, 255}).table(); err == nil {
		t.Fatal("accepted truncated field table")
	}
}
