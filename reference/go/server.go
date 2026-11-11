package main

import (
	"bytes"
	"crypto/subtle"
	"errors"
	"io"
	"net"
	"os"
	"sort"
	"strings"
	"sync"
	"time"
)

type message struct {
	body, props   []byte
	exchange, key string
	redelivered   bool
}
type inFlight struct {
	queue string
	msg   message
}
type channelState struct {
	nextDelivery uint64
	nextPublish  uint64
	outstanding  map[uint64]inFlight
	consumers    map[string]string
	prefetch     uint16
	confirm      bool
}
type consumer struct {
	c       *client
	channel uint16
	tag     string
	noAck   bool
}
type classicQueue struct {
	name       string
	exclusive  uint64
	autoDelete bool
	ready      []message
	consumers  []*consumer
	rr         int
	count      int
	bytes      int
}
type binding struct{ queue, key string }
type exchange struct {
	typ      string
	bindings []binding
}
type broker struct {
	mu         sync.Mutex
	nextID     uint64
	totalBytes int
	queues     map[string]*classicQueue
	exchanges  map[string]*exchange
}
type client struct {
	b         *broker
	sock      net.Conn
	id        uint64
	writeMu   sync.Mutex
	closeOnce sync.Once
	channels  map[uint16]*channelState // exclusively under b.mu
	closing   map[uint16]bool          // channel.close awaiting close-ok, under b.mu
	frameMax  int                      // immutable after connection.tune-ok
}

func newBroker() *broker {
	return &broker{
		queues: make(map[string]*classicQueue),
		exchanges: map[string]*exchange{
			"amq.direct": {typ: "direct"},
			"amq.fanout": {typ: "fanout"},
			"amq.topic":  {typ: "topic"},
		},
	}
}
func (b *broker) serve(sock net.Conn) {
	b.mu.Lock()
	b.nextID++
	id := b.nextID
	b.mu.Unlock()
	c := &client{b: b, sock: sock, id: id, channels: make(map[uint16]*channelState), closing: make(map[uint16]bool), frameMax: maxFrame}
	defer c.close()
	if err := c.handshake(); err != nil {
		return
	}
	for {
		_ = sock.SetReadDeadline(time.Now().Add(120 * time.Second))
		f, err := c.readFrame()
		if err != nil {
			return
		}
		if f.typ == frameHeartbeat {
			continue
		}
		if f.typ != frameMethod {
			return
		}
		class, op, params, err := decodeMethod(f.body)
		if err != nil {
			return
		}
		if f.channel == 0 {
			if class == 10 && op == 50 {
				_ = c.sendMethod(0, 10, 51, nil)
			}
			return
		}
		if f.channel > maxChannels {
			return
		}
		if class == 20 && op == 10 {
			if err := c.openChannel(f.channel, params); err != nil {
				return
			}
			continue
		}
		if class == 20 && op == 40 {
			c.dropChannel(f.channel)
			_ = c.sendMethod(f.channel, 20, 41, nil)
			continue
		}
		if class == 20 && op == 41 {
			b.mu.Lock()
			closing := c.closing[f.channel]
			delete(c.closing, f.channel)
			b.mu.Unlock()
			if !closing {
				return
			} // forged close-ok on an active/unknown channel
			continue
		}
		b.mu.Lock()
		_, ok := c.channels[f.channel]
		b.mu.Unlock()
		if !ok {
			return
		}
		if err := c.command(f.channel, class, op, params); err != nil {
			return
		}
	}
}
func (c *client) close() {
	c.closeOnce.Do(func() {
		_ = c.sock.Close()
		var affected []string
		c.b.mu.Lock()
		for channel := range c.channels {
			affected = append(affected, c.dropChannelLocked(channel)...)
		}
		for name, q := range c.b.queues {
			if q.exclusive == c.id {
				c.b.totalBytes -= q.bytes
				delete(c.b.queues, name)
				// A deleted exclusive queue must not leave bindings that could
				// unexpectedly route into a later queue with the same name.
				for _, exchange := range c.b.exchanges {
					kept := exchange.bindings[:0]
					for _, binding := range exchange.bindings {
						if binding.queue != name {
							kept = append(kept, binding)
						}
					}
					exchange.bindings = kept
				}
			}
		}
		c.b.mu.Unlock()
		for _, name := range affected {
			c.b.dispatch(name)
		}
	})
}
func (c *client) dropChannel(ch uint16) {
	c.b.mu.Lock()
	affected := c.dropChannelLocked(ch)
	c.b.mu.Unlock()
	for _, q := range affected {
		c.b.dispatch(q)
	}
}
func (c *client) dropChannelLocked(ch uint16) []string {
	state := c.channels[ch]
	if state == nil {
		return nil
	}
	delete(c.channels, ch)
	var affected []string
	keys := make([]uint64, 0, len(state.outstanding))
	for tag := range state.outstanding {
		keys = append(keys, tag)
	}
	sort.Slice(keys, func(i, j int) bool { return keys[i] > keys[j] })
	for _, tag := range keys {
		item := state.outstanding[tag]
		if q := c.b.queues[item.queue]; q != nil {
			item.msg.redelivered = true
			q.ready = append([]message{item.msg}, q.ready...)
			affected = append(affected, item.queue)
		}
	}
	for name, q := range c.b.queues {
		n := q.consumers[:0]
		for _, con := range q.consumers {
			if con.c != c || con.channel != ch {
				n = append(n, con)
			}
		}
		if len(n) != len(q.consumers) {
			affected = append(affected, name)
		}
		q.consumers = n
	}
	return affected
}

// readFrame enforces the negotiated per-connection frame size before dispatch.
func (c *client) readFrame() (frame, error) {
	f, err := readFrame(c.sock)
	if err != nil {
		return frame{}, err
	}
	if len(f.body)+8 > c.frameMax {
		return frame{}, errors.New("frame exceeds negotiated frame_max")
	}
	return f, nil
}

func (c *client) sendFrames(fs ...frame) error {
	c.writeMu.Lock()
	defer c.writeMu.Unlock()
	_ = c.sock.SetWriteDeadline(time.Now().Add(10 * time.Second))
	for _, f := range fs {
		if len(f.body)+8 > c.frameMax {
			return errors.New("outgoing frame exceeds negotiated frame_max")
		}
		if err := writeFrame(c.sock, f); err != nil {
			return err
		}
	}
	return nil
}
func (c *client) sendMethod(ch, class, op uint16, params []byte) error {
	return c.sendFrames(frame{typ: frameMethod, channel: ch, body: method(class, op, params)})
}
func (c *client) sendContent(ch uint16, op uint16, args []byte, m message) error {
	var fs []frame
	fs = append(fs, frame{typ: frameMethod, channel: ch, body: method(60, op, args)})
	props := m.props
	if len(props) == 0 {
		props = []byte{0, 0}
	}
	header := append(append(append(u16(60), u16(0)...), u64(uint64(len(m.body)))...), props...)
	fs = append(fs, frame{typ: frameHeader, channel: ch, body: header})
	for offset := 0; offset < len(m.body); {
		end := offset + c.frameMax - 8
		if end > len(m.body) {
			end = len(m.body)
		}
		fs = append(fs, frame{typ: frameBody, channel: ch, body: m.body[offset:end]})
		offset = end
	}
	return c.sendFrames(fs...)
}
func (c *client) expect(ch, class, op uint16) ([]byte, error) {
	f, err := c.readFrame()
	if err != nil {
		return nil, err
	}
	if f.channel != ch || f.typ != frameMethod {
		return nil, errors.New("wrong connection stage")
	}
	gotC, gotO, params, err := decodeMethod(f.body)
	if err != nil || gotC != class || gotO != op {
		return nil, errors.New("unexpected handshake method")
	}
	return params, nil
}
func (c *client) handshake() error {
	_ = c.sock.SetDeadline(time.Now().Add(10 * time.Second))
	got := make([]byte, len(protocolHeader))
	if _, err := io.ReadFull(c.sock, got); err != nil {
		return err
	}
	if !bytes.Equal(got, protocolHeader) {
		return errors.New("expected AMQP 0-9-1")
	}
	start := []byte{0, 9}
	start = append(start, tableEmpty()...)
	start = append(start, long([]byte("PLAIN"))...)
	start = append(start, long([]byte("en_US"))...)
	if err := c.sendMethod(0, 10, 10, start); err != nil {
		return err
	}
	p, err := c.expect(0, 10, 11)
	if err != nil {
		return err
	}
	d := parse(p)
	if _, err = d.table(); err != nil {
		return err
	}
	mech, err := d.short()
	if err != nil || mech != "PLAIN" {
		return errors.New("only PLAIN supported")
	}
	response, err := d.long()
	if err != nil {
		return err
	}
	if _, err = d.short(); err != nil {
		return err
	}
	if d.remaining() != 0 {
		return errors.New("trailing start-ok")
	}
	parts := bytes.Split(response, []byte{0})
	if len(parts) != 3 {
		return errors.New("invalid PLAIN response")
	}
	user := os.Getenv("RMQ_USER")
	if user == "" {
		user = "guest"
	}
	pass := os.Getenv("RMQ_PASS")
	if pass == "" {
		pass = "guest"
	}
	if subtle.ConstantTimeCompare(parts[1], []byte(user)) != 1 ||
		subtle.ConstantTimeCompare(parts[2], []byte(pass)) != 1 {
		return errors.New("bad credentials")
	}
	tune := append(append(u16(maxChannels), u32(maxFrame)...), u16(0)...)
	if err = c.sendMethod(0, 10, 30, tune); err != nil {
		return err
	}
	p, err = c.expect(0, 10, 31)
	if err != nil {
		return err
	}
	d = parse(p)
	channels, err := d.uint16()
	if err != nil {
		return err
	}
	frameLimit, err := d.uint32()
	if err != nil {
		return err
	}
	heartbeat, err := d.uint16()
	if err != nil {
		return err
	}
	if d.remaining() != 0 || channels > maxChannels || (frameLimit != 0 && (frameLimit < 4096 || frameLimit > maxFrame)) || heartbeat != 0 {
		return errors.New("unsupported tune settings")
	}
	if frameLimit != 0 {
		c.frameMax = int(frameLimit)
	}
	p, err = c.expect(0, 10, 40)
	if err != nil {
		return err
	}
	d = parse(p)
	vhost, err := d.short()
	if err != nil || vhost != "/" {
		return errors.New("only / vhost supported")
	}
	if _, err = d.short(); err != nil {
		return err
	}
	if _, err = d.byte(); err != nil {
		return err
	}
	if d.remaining() != 0 {
		return errors.New("trailing connection.open")
	}
	if err = c.sendMethod(0, 10, 41, short("")); err != nil {
		return err
	}
	return c.sock.SetDeadline(time.Time{})
}
func (c *client) openChannel(ch uint16, p []byte) error {
	d := parse(p)
	if _, err := d.short(); err != nil || d.remaining() != 0 {
		return errors.New("bad channel.open")
	}
	c.b.mu.Lock()
	_, exists := c.channels[ch]
	if c.closing[ch] {
		exists = true
	} // do not reuse channel before channel.close-ok
	if !exists {
		c.channels[ch] = &channelState{outstanding: make(map[uint64]inFlight), consumers: make(map[string]string)}
	}
	c.b.mu.Unlock()
	if exists {
		return errors.New("duplicate channel")
	}
	return c.sendMethod(ch, 20, 11, long(nil))
}
func (c *client) channelError(ch, reply, class, op uint16, reason string) error {
	c.dropChannel(ch)
	c.b.mu.Lock()
	c.closing[ch] = true
	c.b.mu.Unlock()
	if len(reason) > 150 {
		reason = reason[:150]
	}
	args := append(u16(reply), short(reason)...)
	args = append(args, u16(class)...)
	args = append(args, u16(op)...)
	return c.sendMethod(ch, 20, 40, args)
}
func (c *client) command(ch, class, op uint16, p []byte) error {
	switch {
	case class == 40 && op == 10:
		return c.exchangeDeclare(ch, p)
	case class == 50 && op == 10:
		return c.queueDeclare(ch, p)
	case class == 50 && op == 20:
		return c.queueBind(ch, p)
	case class == 60 && op == 10:
		return c.qos(ch, p)
	case class == 60 && op == 20:
		return c.consume(ch, p)
	case class == 60 && op == 30:
		return c.cancel(ch, p)
	case class == 60 && op == 40:
		return c.publish(ch, p)
	case class == 60 && op == 70:
		return c.get(ch, p)
	case class == 60 && op == 80:
		return c.ack(ch, p, 0)
	case class == 60 && op == 90:
		return c.ack(ch, p, 1)
	case class == 60 && op == 120:
		return c.ack(ch, p, 2)
	case class == 85 && op == 10:
		return c.confirm(ch, p)
	default:
		return c.channelError(ch, 540, class, op, "method not implemented")
	}
}
func (c *client) exchangeDeclare(ch uint16, p []byte) error {
	d := parse(p)
	_, err := d.uint16()
	if err != nil {
		return err
	}
	name, err := d.short()
	if err != nil {
		return err
	}
	typ, err := d.short()
	if err != nil {
		return err
	}
	bits, err := d.byte()
	if err != nil {
		return err
	}
	args, err := d.table()
	if err != nil || d.remaining() != 0 {
		return errors.New("bad exchange.declare")
	}
	if name == "" || strings.HasPrefix(name, "amq.") {
		return c.channelError(ch, 403, 40, 10, "reserved exchange name")
	}
	if bits&^byte(17) != 0 || len(args) > 0 {
		return c.channelError(ch, 540, 40, 10, "durable/auto-delete/internal/arguments not supported")
	}
	if typ != "direct" && typ != "fanout" && typ != "topic" {
		return c.channelError(ch, 540, 40, 10, "exchange type not implemented")
	}
	c.b.mu.Lock()
	existing := c.b.exchanges[name]
	if existing == nil && bits&1 == 0 {
		c.b.exchanges[name] = &exchange{typ: typ}
	}
	c.b.mu.Unlock()
	if existing == nil && bits&1 != 0 {
		return c.channelError(ch, 404, 40, 10, "exchange not found")
	}
	if existing != nil && existing.typ != typ {
		return c.channelError(ch, 406, 40, 10, "exchange type mismatch")
	}
	if bits&16 == 0 {
		return c.sendMethod(ch, 40, 11, nil)
	}
	return nil
}
func (c *client) queueDeclare(ch uint16, p []byte) error {
	d := parse(p)
	_, err := d.uint16()
	if err != nil {
		return err
	}
	name, err := d.short()
	if err != nil {
		return err
	}
	flags, err := d.byte()
	if err != nil {
		return err
	}
	args, err := d.table()
	if err != nil || d.remaining() != 0 {
		return errors.New("bad queue.declare")
	}
	if name == "" {
		return c.channelError(ch, 540, 50, 10, "server-named queues not implemented")
	}
	if flags&^byte(21) != 0 || len(args) > 0 {
		return c.channelError(ch, 540, 50, 10, "durable/auto-delete/queue arguments not supported")
	}
	c.b.mu.Lock()
	q := c.b.queues[name]
	if q == nil && flags&1 == 0 && len(c.b.queues) < 256 {
		q = &classicQueue{name: name}
		if flags&4 != 0 {
			q.exclusive = c.id
		}
		c.b.queues[name] = q
	}
	var count, consumers uint32
	if q != nil {
		count = uint32(len(q.ready))
		consumers = uint32(len(q.consumers))
	}
	c.b.mu.Unlock()
	if q == nil {
		return c.channelError(ch, 404, 50, 10, "queue not found")
	}
	if q.exclusive != 0 && q.exclusive != c.id {
		return c.channelError(ch, 405, 50, 10, "queue locked")
	}
	if flags&4 != 0 && q.exclusive != c.id {
		return c.channelError(ch, 406, 50, 10, "exclusive mismatch")
	}
	if flags&16 == 0 {
		reply := append(append(short(name), u32(count)...), u32(consumers)...)
		return c.sendMethod(ch, 50, 11, reply)
	}
	return nil
}
func (c *client) queueBind(ch uint16, p []byte) error {
	d := parse(p)
	_, err := d.uint16()
	if err != nil {
		return err
	}
	qName, err := d.short()
	if err != nil {
		return err
	}
	eName, err := d.short()
	if err != nil {
		return err
	}
	key, err := d.short()
	if err != nil {
		return err
	}
	bits, err := d.byte()
	if err != nil {
		return err
	}
	args, err := d.table()
	if err != nil || d.remaining() != 0 {
		return errors.New("bad queue.bind")
	}
	if len(args) > 0 || bits&^byte(1) != 0 {
		return c.channelError(ch, 540, 50, 20, "binding arguments or reserved flags unsupported")
	}
	if eName == "" {
		return c.channelError(ch, 403, 50, 20, "default exchange binds automatically")
	}
	c.b.mu.Lock()
	q := c.b.queues[qName]
	e := c.b.exchanges[eName]
	if q != nil && e != nil && (q.exclusive == 0 || q.exclusive == c.id) {
		exists := false
		for _, b := range e.bindings {
			if b.queue == qName && b.key == key {
				exists = true
				break
			}
		}
		if !exists {
			e.bindings = append(e.bindings, binding{queue: qName, key: key})
		}
	}
	c.b.mu.Unlock()
	if q == nil || e == nil {
		return c.channelError(ch, 404, 50, 20, "queue or exchange not found")
	}
	if q.exclusive != 0 && q.exclusive != c.id {
		return c.channelError(ch, 405, 50, 20, "queue locked")
	}
	if bits&1 == 0 {
		return c.sendMethod(ch, 50, 21, nil)
	}
	return nil
}
func topicMatch(pattern, key string) bool {
	p := strings.Split(pattern, ".")
	k := strings.Split(key, ".")
	dp := make([][]bool, len(p)+1)
	for i := range dp {
		dp[i] = make([]bool, len(k)+1)
	}
	dp[len(p)][len(k)] = true
	for i := len(p) - 1; i >= 0; i-- {
		for j := len(k); j >= 0; j-- {
			switch p[i] {
			case "#":
				dp[i][j] = dp[i+1][j] || (j < len(k) && dp[i][j+1])
			case "*":
				dp[i][j] = j < len(k) && dp[i+1][j+1]
			default:
				dp[i][j] = j < len(k) && p[i] == k[j] && dp[i+1][j+1]
			}
		}
	}
	return dp[0][0]
}
func (b *broker) targets(exchangeName, key string) ([]string, error) {
	if exchangeName == "" {
		if b.queues[key] != nil {
			return []string{key}, nil
		}
		return nil, nil
	}
	e := b.exchanges[exchangeName]
	if e == nil {
		return nil, errors.New("exchange not found")
	}
	seen := make(map[string]bool)
	var result []string
	for _, bind := range e.bindings {
		match := e.typ == "fanout" || (e.typ == "direct" && bind.key == key) || (e.typ == "topic" && topicMatch(bind.key, key))
		if match && b.queues[bind.queue] != nil && !seen[bind.queue] {
			seen[bind.queue] = true
			result = append(result, bind.queue)
		}
	}
	return result, nil
}
func (c *client) readContent(ch uint16, exchange, key string) (message, error) {
	f, err := c.readFrame()
	if err != nil {
		return message{}, err
	}
	if f.typ != frameHeader || f.channel != ch || len(f.body) < 14 {
		return message{}, errors.New("invalid content header")
	}
	d := parse(f.body)
	class, err := d.uint16()
	if err != nil {
		return message{}, err
	}
	weight, err := d.uint16()
	if err != nil {
		return message{}, err
	}
	size, err := d.uint64()
	if err != nil {
		return message{}, err
	}
	if class != 60 || weight != 0 || size > maxBody {
		return message{}, errors.New("invalid content class or size")
	}
	props, err := d.bytes(d.remaining())
	if err != nil {
		return message{}, err
	}
	if err := validateBasicProperties(props); err != nil {
		return message{}, err
	}
	data := make([]byte, 0, int(size))
	for uint64(len(data)) < size {
		part, err := c.readFrame()
		if err != nil {
			return message{}, err
		}
		if part.typ != frameBody || part.channel != ch || len(part.body) == 0 || uint64(len(data)+len(part.body)) > size {
			return message{}, errors.New("invalid content body")
		}
		data = append(data, part.body...)
	}
	return message{exchange: exchange, key: key, body: data, props: props}, nil
}
func (c *client) publish(ch uint16, p []byte) error {
	d := parse(p)
	_, err := d.uint16()
	if err != nil {
		return err
	}
	exchangeName, err := d.short()
	if err != nil {
		return err
	}
	key, err := d.short()
	if err != nil {
		return err
	}
	flags, err := d.byte()
	if err != nil || d.remaining() != 0 {
		return errors.New("bad basic.publish")
	}
	m, err := c.readContent(ch, exchangeName, key)
	if err != nil {
		return err
	}
	if flags&^byte(1) != 0 {
		return c.channelError(ch, 540, 60, 40, "immediate or reserved publish flags unsupported")
	}
	c.b.mu.Lock()
	targets, err := c.b.targets(exchangeName, key)
	if err == nil {
		if c.b.totalBytes+len(m.body)*len(targets) > 64<<20 {
			err = errors.New("broker full")
		}
		for _, qName := range targets {
			q := c.b.queues[qName]
			if q.count >= maxQueued || q.bytes+len(m.body) > 16<<20 {
				err = errors.New("queue full")
				break
			}
		}
	}
	if err == nil {
		for _, qName := range targets {
			q := c.b.queues[qName]
			q.ready = append(q.ready, m)
			q.count++
			q.bytes += len(m.body)
			c.b.totalBytes += len(m.body)
		}
	}
	state := c.channels[ch]
	var seq uint64
	confirmed := state != nil && state.confirm
	if confirmed && err == nil {
		state.nextPublish++
		seq = state.nextPublish
	}
	c.b.mu.Unlock()
	if err != nil {
		if err.Error() == "exchange not found" {
			return c.channelError(ch, 404, 60, 40, err.Error())
		}
		return c.channelError(ch, 506, 60, 40, "queue resource limit")
	}
	if len(targets) == 0 && flags&1 != 0 {
		ret := append(u16(312), short("NO_ROUTE")...)
		ret = append(ret, short(exchangeName)...)
		ret = append(ret, short(key)...)
		if err := c.sendContent(ch, 50, ret, m); err != nil {
			return err
		}
	}
	for _, name := range targets {
		c.b.dispatch(name)
	}
	if confirmed {
		return c.sendMethod(ch, 60, 80, append(u64(seq), byte(0)))
	}
	return nil
}
func (c *client) qos(ch uint16, p []byte) error {
	d := parse(p)
	size, err := d.uint32()
	if err != nil {
		return err
	}
	count, err := d.uint16()
	if err != nil {
		return err
	}
	bits, err := d.byte()
	if err != nil || d.remaining() != 0 {
		return errors.New("bad qos")
	}
	if size != 0 || bits != 0 {
		return c.channelError(ch, 540, 60, 10, "global/prefetch-size not implemented")
	}
	c.b.mu.Lock()
	c.channels[ch].prefetch = count
	c.b.mu.Unlock()
	return c.sendMethod(ch, 60, 11, nil)
}
func (c *client) consume(ch uint16, p []byte) error {
	d := parse(p)
	_, err := d.uint16()
	if err != nil {
		return err
	}
	name, err := d.short()
	if err != nil {
		return err
	}
	tag, err := d.short()
	if err != nil {
		return err
	}
	bits, err := d.byte()
	if err != nil {
		return err
	}
	args, err := d.table()
	if err != nil || d.remaining() != 0 {
		return errors.New("bad consume")
	}
	if tag == "" || bits&^byte(10) != 0 || len(args) > 0 {
		return c.channelError(ch, 540, 60, 20, "consumer feature not implemented")
	}
	c.b.mu.Lock()
	q := c.b.queues[name]
	state := c.channels[ch]
	if q != nil && (q.exclusive == 0 || q.exclusive == c.id) {
		if _, exists := state.consumers[tag]; exists {
			c.b.mu.Unlock()
			return c.channelError(ch, 406, 60, 20, "consumer tag already in use")
		}
		state.consumers[tag] = name
		q.consumers = append(q.consumers, &consumer{c: c, channel: ch, tag: tag, noAck: bits&2 != 0})
	}
	c.b.mu.Unlock()
	if q == nil {
		return c.channelError(ch, 404, 60, 20, "queue missing")
	}
	if q.exclusive != 0 && q.exclusive != c.id {
		return c.channelError(ch, 405, 60, 20, "queue locked")
	}
	if bits&8 == 0 {
		if err := c.sendMethod(ch, 60, 21, short(tag)); err != nil {
			return err
		}
	}
	c.b.dispatch(name)
	return nil
}
func (c *client) cancel(ch uint16, p []byte) error {
	d := parse(p)
	tag, err := d.short()
	if err != nil {
		return err
	}
	bits, err := d.byte()
	if err != nil || d.remaining() != 0 {
		return errors.New("bad cancel")
	}
	if bits&^byte(1) != 0 {
		return c.channelError(ch, 540, 60, 30, "reserved cancel flags")
	}
	c.b.mu.Lock()
	name := c.channels[ch].consumers[tag]
	delete(c.channels[ch].consumers, tag)
	if q := c.b.queues[name]; q != nil {
		remaining := q.consumers[:0]
		for _, con := range q.consumers {
			if con.c != c || con.channel != ch || con.tag != tag {
				remaining = append(remaining, con)
			}
		}
		q.consumers = remaining
	}
	c.b.mu.Unlock()
	if bits&1 == 0 {
		return c.sendMethod(ch, 60, 31, short(tag))
	}
	return nil
}
func (b *broker) dispatch(name string) {
	for {
		b.mu.Lock()
		q := b.queues[name]
		if q == nil || len(q.ready) == 0 || len(q.consumers) == 0 {
			b.mu.Unlock()
			return
		}
		var chosen *consumer
		for i := 0; i < len(q.consumers); i++ {
			idx := (q.rr + i) % len(q.consumers)
			co := q.consumers[idx]
			st := co.c.channels[co.channel]
			if st == nil {
				continue
			}
			if st.prefetch != 0 && len(st.outstanding) >= int(st.prefetch) {
				continue
			}
			chosen = co
			q.rr = (idx + 1) % len(q.consumers)
			break
		}
		if chosen == nil {
			b.mu.Unlock()
			return
		}
		m := q.ready[0]
		q.ready = q.ready[1:]
		st := chosen.c.channels[chosen.channel]
		st.nextDelivery++
		tag := st.nextDelivery
		if !chosen.noAck {
			st.outstanding[tag] = inFlight{queue: name, msg: m}
		} else {
			q.count--
			q.bytes -= len(m.body)
			b.totalBytes -= len(m.body)
		}
		b.mu.Unlock()
		args := append(short(chosen.tag), u64(tag)...)
		flag := byte(0)
		if m.redelivered {
			flag = 1
		}
		args = append(args, flag)
		args = append(args, short(m.exchange)...)
		args = append(args, short(m.key)...)
		if err := chosen.c.sendContent(chosen.channel, 60, args, m); err != nil {
			chosen.c.close()
			return
		}
	}
}
func (c *client) get(ch uint16, p []byte) error {
	d := parse(p)
	_, err := d.uint16()
	if err != nil {
		return err
	}
	name, err := d.short()
	if err != nil {
		return err
	}
	noAck, err := d.byte()
	if err != nil || d.remaining() != 0 {
		return errors.New("bad basic.get")
	}
	if noAck&^byte(1) != 0 {
		return c.channelError(ch, 540, 60, 70, "reserved get flags")
	}
	c.b.mu.Lock()
	q := c.b.queues[name]
	if q == nil {
		c.b.mu.Unlock()
		return c.channelError(ch, 404, 60, 70, "queue missing")
	}
	if q.exclusive != 0 && q.exclusive != c.id {
		c.b.mu.Unlock()
		return c.channelError(ch, 405, 60, 70, "queue locked")
	}
	if len(q.ready) == 0 {
		c.b.mu.Unlock()
		return c.sendMethod(ch, 60, 72, short(""))
	}
	m := q.ready[0]
	q.ready = q.ready[1:]
	st := c.channels[ch]
	st.nextDelivery++
	tag := st.nextDelivery
	if noAck&1 == 0 {
		st.outstanding[tag] = inFlight{queue: name, msg: m}
	} else {
		q.count--
		q.bytes -= len(m.body)
		c.b.totalBytes -= len(m.body)
	}
	count := uint32(len(q.ready))
	c.b.mu.Unlock()
	args := append(u64(tag), byte(0))
	if m.redelivered {
		args[len(args)-1] = 1
	}
	args = append(args, short(m.exchange)...)
	args = append(args, short(m.key)...)
	args = append(args, u32(count)...)
	return c.sendContent(ch, 71, args, m)
}
func (c *client) ack(ch uint16, p []byte, mode int) error {
	d := parse(p)
	tag, err := d.uint64()
	if err != nil {
		return err
	}
	bits, err := d.byte()
	if err != nil || d.remaining() != 0 {
		return errors.New("bad ack/nack")
	}
	if (mode != 2 && bits&^byte(1) != 0) || (mode == 2 && bits&^byte(3) != 0) {
		var op uint16 = 80
		if mode == 1 {
			op = 90
		} else if mode == 2 {
			op = 120
		}
		return c.channelError(ch, 540, 60, op, "reserved acknowledgement flags")
	}
	multiple := mode != 1 && bits&1 != 0
	requeue := (mode == 1 && bits&1 != 0) || (mode == 2 && bits&2 != 0)
	c.b.mu.Lock()
	st := c.channels[ch]
	tags := make([]uint64, 0)
	for n := range st.outstanding {
		if (multiple && (tag == 0 || n <= tag)) || (!multiple && n == tag) {
			tags = append(tags, n)
		}
	}
	if len(tags) == 0 {
		c.b.mu.Unlock()
		var op uint16 = 80
		if mode == 1 {
			op = 90
		} else if mode == 2 {
			op = 120
		}
		return c.channelError(ch, 406, 60, op, "unknown delivery tag")
	}
	sort.Slice(tags, func(i, j int) bool { return tags[i] > tags[j] })
	affected := make(map[string]bool)
	for _, n := range tags {
		item := st.outstanding[n]
		delete(st.outstanding, n)
		if requeue {
			if q := c.b.queues[item.queue]; q != nil {
				item.msg.redelivered = true
				q.ready = append([]message{item.msg}, q.ready...)
				affected[item.queue] = true
			}
		} else {
			if q := c.b.queues[item.queue]; q != nil {
				q.count--
				q.bytes -= len(item.msg.body)
				c.b.totalBytes -= len(item.msg.body)
			}
			affected[item.queue] = true
		}
	}
	c.b.mu.Unlock()
	for name := range affected {
		c.b.dispatch(name)
	}
	return nil
}
func (c *client) confirm(ch uint16, p []byte) error {
	d := parse(p)
	flags, err := d.byte()
	if err != nil || d.remaining() != 0 {
		return errors.New("bad confirm.select")
	}
	if flags&^byte(1) != 0 {
		return c.channelError(ch, 540, 85, 10, "reserved confirm flags")
	}
	c.b.mu.Lock()
	c.channels[ch].confirm = true
	c.b.mu.Unlock()
	if flags&1 == 0 {
		return c.sendMethod(ch, 85, 11, nil)
	}
	return nil
}

// validateBasicProperties fails closed on malformed BASIC content header property
// flags and lengths. Tables are length-delimited and opaque in this reference;
// this check does not claim full RabbitMQ field-table type parity.
func validateBasicProperties(props []byte) error {
	d := parse(props)
	flags, err := d.uint16()
	if err != nil {
		return err
	}
	if flags&3 != 0 {
		return errors.New("reserved or continuation property flags")
	}
	for bit := 15; bit >= 2; bit-- {
		if flags&(uint16(1)<<uint(bit)) == 0 {
			continue
		}
		switch bit {
		case 15, 14, 10, 9, 8, 7, 5, 4, 3, 2:
			_, err = d.short()
		case 13:
			_, err = d.table()
		case 12, 11:
			var field byte
			field, err = d.byte()
			if err == nil && bit == 12 && field != 1 && field != 2 {
				err = errors.New("invalid delivery-mode")
			}
		case 6:
			_, err = d.uint64()
		}
		if err != nil {
			return err
		}
	}
	if d.remaining() != 0 {
		return errors.New("trailing BASIC properties")
	}
	return nil
}
