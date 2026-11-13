/** Independent deterministic Java classic queue trace; compare Rust output
 * byte-for-byte in the same exact-head CI job. NOT Atto or AMQP evidence. */
public final class ClassicQueueTrace {
    private static long hash = 0xcbf29ce484222325L;
    private static long events;
    private static ClassicQueueReference.Channel channel(long id) {
        return new ClassicQueueReference.Channel(1, id, 1, 1);
    }
    private static void event(long kind, long value) {
        if (kind < 0 || kind >= 256 || value < 0 || value >= (1L << 56))
            throw new AssertionError("invalid trace event");
        long packed = kind << 56 | value;
        for (int i = 0; i < 8; i++) {
            hash ^= (packed >>> (8 * i)) & 255;
            hash *= 0x100000001b3L;
        }
        events++;
    }
    private static void ok(boolean valid, String reason) {
        if (!valid) throw new AssertionError(reason);
    }
    public static void main(String[] args) throws Exception {
        var q = new ClassicQueueReference(4096, 1024 * 1024);
        for (long i = 0; i < 256; i++) {
            long id = q.publish(new byte[]{(byte)(i % 251), (byte)((i * 3) % 251)});
            event(1, id);
        }
        for (long i = 1; i <= 64; i++) {
            var c = channel(i);
            var delivery = q.reserve(c, 1, false);
            ok(delivery != null && delivery.message().id() == i, "FIFO");
            event(2, delivery.message().id());
            event(3, delivery.tag());
            ok(q.reserve(c, 1, false) == null, "per-channel prefetch");
            event(11, 1);
        }
        for (long i = 1; i <= 64; i++) {
            var decision = i % 2 == 1
                    ? ClassicQueueReference.Settlement.ACK
                    : ClassicQueueReference.Settlement.REQUEUE;
            int count = q.settle(channel(i), 0, true, decision);
            event(4, count);
            event(5, i % 2);
        }
        for (long i = 0; i < 32; i++) {
            var delivery = q.reserve(channel(1001), 0, false);
            ok(delivery != null && delivery.message().id() == 64 - i * 2,
                    "individually requeued deliveries are newest first");
            ok(delivery.message().redelivered(), "requeue flag preserved");
            event(6, delivery.message().id());
            event(7, delivery.tag());
            event(8, delivery.message().redelivered() ? 1 : 0);
        }
        int count = q.settle(channel(1001), 0, true,
                ClassicQueueReference.Settlement.ACK);
        ok(count == 32, "batch ACK");
        event(9, count);
        int closed = q.closeChannel(channel(1));
        ok(closed == 0, "idempotent drained close");
        event(10, closed);
        q.assertInvariants();
        System.out.println("RMQ_TRACE_HASH=" + Long.toUnsignedString(hash)
                + " EVENTS=" + events + " READY=" + q.ready()
                + " UNACKED=" + q.unsettled()
                + " BYTES=" + q.chargedBytes()
                + " ATTO_GUEST=NOT_EXECUTED");
    }
}
