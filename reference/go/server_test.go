package main

import (
	"bytes"
	"encoding/binary"
	"net"
	"testing"
	"time"
)

func harness(t *testing.T) (net.Conn, *broker) {
	t.Helper()
	server, peer := net.Pipe()
	b := newBroker()
	go b.serve(server)
	_ = peer.SetDeadline(time.Now().Add(5 * time.Second))
	if _, err := peer.Write(protocolHeader); err != nil {
		t.Fatal(err)
	}
	receiveMethod(t, peer, 0, 10, 10)
	startOK := append(tableEmpty(), short("PLAIN")...)
	startOK = append(startOK, long([]byte{0, 'g', 'u', 'e', 's', 't', 0, 'g', 'u', 'e', 's', 't'})...)
	startOK = append(startOK, short("en_US")...)
	sendMethod(t, peer, 0, 10, 11, startOK)
	receiveMethod(t, peer, 0, 10, 30)
	tuneOK := append(append(u16(maxChannels), u32(maxFrame)...), u16(0)...)
	sendMethod(t, peer, 0, 10, 31, tuneOK)
	open := append(short("/"), short("")...)
	open = append(open, 0)
	sendMethod(t, peer, 0, 10, 40, open)
	receiveMethod(t, peer, 0, 10, 41)
	t.Cleanup(func() { _ = peer.Close() })
	return peer, b
}
func sendMethod(t *testing.T, c net.Conn, ch, cl, op uint16, args []byte) {
	t.Helper()
	if err := writeFrame(c, frame{typ: frameMethod, channel: ch, body: method(cl, op, args)}); err != nil {
		t.Fatal(err)
	}
}
func receiveMethod(t *testing.T, c net.Conn, ch, cl, op uint16) []byte {
	t.Helper()
	f, err := readFrame(c)
	if err != nil {
		t.Fatal(err)
	}
	if f.typ != frameMethod || f.channel != ch {
		t.Fatalf("bad response frame %+v", f)
	}
	gotC, gotO, args, err := decodeMethod(f.body)
	if err != nil || gotC != cl || gotO != op {
		t.Fatalf("got method %d.%d instead of %d.%d, err=%v", gotC, gotO, cl, op, err)
	}
	return args
}
func openChannel(t *testing.T, c net.Conn, ch uint16) {
	t.Helper()
	sendMethod(t, c, ch, 20, 10, short(""))
	receiveMethod(t, c, ch, 20, 11)
}
func declareQueue(t *testing.T, c net.Conn, ch uint16, name string) {
	t.Helper()
	args := append(u16(0), short(name)...)
	args = append(args, 0)
	args = append(args, tableEmpty()...)
	sendMethod(t, c, ch, 50, 10, args)
	result := receiveMethod(t, c, ch, 50, 11)
	nameGot, err := parse(result).short()
	if err != nil || nameGot != name {
		t.Fatalf("declared %q, got %q, err=%v", name, nameGot, err)
	}
}
func publishBody(t *testing.T, c net.Conn, ch uint16, exchange, key string, body []byte) {
	t.Helper()
	args := append(u16(0), short(exchange)...)
	args = append(args, short(key)...)
	args = append(args, 0)
	sendMethod(t, c, ch, 60, 40, args)
	header := append(append(u16(60), u16(0)...), u64(uint64(len(body)))...)
	header = append(header, 0, 0)
	if err := writeFrame(c, frame{typ: frameHeader, channel: ch, body: header}); err != nil {
		t.Fatal(err)
	}
	if len(body) > 0 {
		if err := writeFrame(c, frame{typ: frameBody, channel: ch, body: body}); err != nil {
			t.Fatal(err)
		}
	}
}
func TestBasicPublishGetAck(t *testing.T) {
	c, _ := harness(t)
	openChannel(t, c, 1)
	declareQueue(t, c, 1, "orders")
	publishBody(t, c, 1, "", "orders", []byte("hello"))
	args := append(u16(0), short("orders")...)
	args = append(args, 0)
	sendMethod(t, c, 1, 60, 70, args)
	response := receiveMethod(t, c, 1, 60, 71)
	tag := binary.BigEndian.Uint64(response[:8])
	f, err := readFrame(c)
	if err != nil || f.typ != frameHeader {
		t.Fatalf("header %v %v", f, err)
	}
	f, err = readFrame(c)
	if err != nil || f.typ != frameBody || !bytes.Equal(f.body, []byte("hello")) {
		t.Fatalf("body %v %v", f, err)
	}
	sendMethod(t, c, 1, 60, 80, append(u64(tag), 0))
	sendMethod(t, c, 1, 60, 70, args)
	receiveMethod(t, c, 1, 60, 72)
}
func TestChannelScopedAckAndRequeue(t *testing.T) {
	c, _ := harness(t)
	openChannel(t, c, 1)
	openChannel(t, c, 2)
	declareQueue(t, c, 1, "jobs")
	publishBody(t, c, 1, "", "jobs", []byte("retry"))
	get := append(append(u16(0), short("jobs")...), 0)
	sendMethod(t, c, 1, 60, 70, get)
	result := receiveMethod(t, c, 1, 60, 71)
	tag := binary.BigEndian.Uint64(result[:8])
	_, _ = readFrame(c)
	_, _ = readFrame(c)
	sendMethod(t, c, 2, 60, 80, append(u64(tag), 0))
	closed := receiveMethod(t, c, 2, 20, 40)
	if code := binary.BigEndian.Uint16(closed[:2]); code != 406 {
		t.Fatalf("wrong channel code %d", code)
	}
	sendMethod(t, c, 2, 20, 41, nil)
	sendMethod(t, c, 1, 60, 120, append(u64(tag), 2))
	sendMethod(t, c, 1, 60, 70, get)
	result = receiveMethod(t, c, 1, 60, 71)
	if result[8] != 1 {
		t.Fatal("requeued delivery not marked redelivered")
	}
	_, _ = readFrame(c)
	body, _ := readFrame(c)
	if !bytes.Equal(body.body, []byte("retry")) {
		t.Fatal("lost requeued message")
	}
}
func TestPublisherConfirmsForVolatileQueues(t *testing.T) {
	c, _ := harness(t)
	openChannel(t, c, 1)
	declareQueue(t, c, 1, "metrics")
	sendMethod(t, c, 1, 85, 10, []byte{0})
	receiveMethod(t, c, 1, 85, 11)
	publishBody(t, c, 1, "", "metrics", []byte("x"))
	args := receiveMethod(t, c, 1, 60, 80)
	if binary.BigEndian.Uint64(args[:8]) != 1 {
		t.Fatalf("wrong publish sequence %x", args)
	}
}
func TestDurableQueueDenied(t *testing.T) {
	c, _ := harness(t)
	openChannel(t, c, 1)
	args := append(append(u16(0), short("durable")...), 2)
	args = append(args, tableEmpty()...)
	sendMethod(t, c, 1, 50, 10, args)
	response := receiveMethod(t, c, 1, 20, 40)
	if got := binary.BigEndian.Uint16(response[:2]); got != 540 {
		t.Fatalf("expected NOT_IMPLEMENTED 540 got %d", got)
	}
}
func TestTopicMatching(t *testing.T) {
	for _, test := range []struct {
		pattern, key string
		want         bool
	}{
		{"a.*", "a.b", true}, {"a.*", "a.b.c", false}, {"a.#", "a", true},
		{"#.events.*", "orders.events.created", true}, {"a.#.b", "a.b", true},
		{"a.#.b", "a.x.y.b", true}, {"a.#.b", "a.x.y.c", false},
	} {
		if got := topicMatch(test.pattern, test.key); got != test.want {
			t.Errorf("%q %q got %v want %v", test.pattern, test.key, got, test.want)
		}
	}
}
