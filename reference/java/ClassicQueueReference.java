import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.NavigableMap;
import java.util.Set;
import java.util.TreeMap;

/**
 * Independent Java classic-queue state-machine reference, no AMQP listener,
 * no Atto guest, persistence, publisher confirms, federation or Raft.
 * Matches the bounded Rust oracle's ready/unacked ownership semantics.
 */
public final class ClassicQueueReference {
    public static final int MAX_MESSAGE_BYTES = 4 * 1024 * 1024;
    public static final int MAX_QUEUE_BYTES = 16 * 1024 * 1024;
    public static final int MAX_QUEUE_MESSAGES = 10_000;

    public enum Error { INVALID_CHANNEL, UNKNOWN_DELIVERY, CLOSED_CHANNEL, QUOTA_EXCEEDED, OVERFLOW }
    public static final class Failure extends Exception {
        public final Error kind;
        public Failure(Error kind) {
            super(kind.name());
            this.kind = kind;
        }
    }
    public record Channel(long connectionEpoch, long connection, int number, long incarnation)
            implements Comparable<Channel> {
        public Channel {
            if (connectionEpoch == 0 || connection == 0 || number < 1 || number > 32
                    || incarnation == 0) throw new IllegalArgumentException("invalid channel");
        }
        @Override public int compareTo(Channel other) {
            int v = Long.compareUnsigned(connectionEpoch, other.connectionEpoch);
            if (v != 0) return v;
            v = Long.compareUnsigned(connection, other.connection);
            if (v != 0) return v;
            v = Integer.compare(number, other.number);
            return v != 0 ? v : Long.compareUnsigned(incarnation, other.incarnation);
        }
    }
    private record Tag(Channel owner, long number) implements Comparable<Tag> {
        @Override public int compareTo(Tag other) {
            int c = owner.compareTo(other.owner);
            return c != 0 ? c : Long.compareUnsigned(number, other.number);
        }
    }
    public static final class Message {
        private final long id;
        private final byte[] payload;
        private boolean redelivered;
        private Message(long id, byte[] value, boolean redelivered) {
            this.id = id;
            this.payload = value.clone();
            this.redelivered = redelivered;
        }
        public long id() { return id; }
        public byte[] payload() { return payload.clone(); }
        public boolean redelivered() { return redelivered; }
        private Message copy() { return new Message(id, payload, redelivered); }
    }
    public record Delivery(Channel channel, long tag, Message message) { }
    public enum Settlement { ACK, REQUEUE, DROP }

    private final ArrayDeque<Message> ready = new ArrayDeque<>();
    private final TreeMap<Tag, Message> unacked = new TreeMap<>();
    private final Map<Channel, Long> nextTag = new HashMap<>();
    private final Set<Channel> closed = new HashSet<>();
    private final int maxMessages;
    private final int maxBytes;
    private long lastMessageId;
    private long chargedBytes;

    public ClassicQueueReference(int maxMessages, int maxBytes) throws Failure {
        if (maxMessages < 1 || maxMessages > MAX_QUEUE_MESSAGES || maxBytes < 1
                || maxBytes > MAX_QUEUE_BYTES) throw new Failure(Error.QUOTA_EXCEEDED);
        this.maxMessages = maxMessages;
        this.maxBytes = maxBytes;
    }
    public synchronized int ready() { return ready.size(); }
    public synchronized int unsettled() { return unacked.size(); }
    public synchronized int totalMessages() { return ready.size() + unacked.size(); }
    public synchronized long chargedBytes() { return chargedBytes; }
    private NavigableMap<Tag, Message> forChannel(Channel channel) {
        return unacked.subMap(new Tag(channel, 0), true, new Tag(channel, -1L), true);
    }
    public synchronized int outstandingFor(Channel channel) {
        return forChannel(channel).size();
    }
    public synchronized long publish(byte[] input) throws Failure {
        if (input == null || input.length > MAX_MESSAGE_BYTES
                || totalMessages() >= maxMessages || input.length > maxBytes - chargedBytes)
            throw new Failure(Error.QUOTA_EXCEEDED);
        if (lastMessageId == Long.MAX_VALUE) throw new Failure(Error.OVERFLOW);
        long id = ++lastMessageId;
        chargedBytes += input.length;
        ready.addLast(new Message(id, input, false));
        return id;
    }
    public synchronized Delivery reserve(Channel owner, int prefetch, boolean autoAck) throws Failure {
        if (prefetch < 0) throw new Failure(Error.QUOTA_EXCEEDED);
        if (closed.contains(owner)) throw new Failure(Error.CLOSED_CHANNEL);
        if (ready.isEmpty() || (!autoAck && prefetch != 0 && outstandingFor(owner) >= prefetch))
            return null;
        long previous = nextTag.getOrDefault(owner, 0L);
        if (previous == Long.MAX_VALUE) throw new Failure(Error.OVERFLOW);
        long tag = previous + 1;
        Message owned = ready.removeFirst();
        nextTag.put(owner, tag);
        if (autoAck) chargedBytes -= owned.payload.length;
        else unacked.put(new Tag(owner, tag), owned);
        return new Delivery(owner, tag, owned.copy());
    }
    public synchronized int settle(Channel owner, long tag, boolean multiple, Settlement decision)
            throws Failure {
        if (closed.contains(owner)) throw new Failure(Error.CLOSED_CHANNEL);
        if (tag == 0 && !multiple) throw new Failure(Error.UNKNOWN_DELIVERY);
        if (decision == null) throw new IllegalArgumentException("decision");
        List<Tag> selected = new ArrayList<>();
        if (multiple) {
            for (Tag key : forChannel(owner).keySet()) {
                if (tag == 0 || Long.compareUnsigned(key.number, tag) <= 0) selected.add(key);
            }
        } else if (unacked.containsKey(new Tag(owner, tag))) {
            selected.add(new Tag(owner, tag));
        }
        if (selected.isEmpty()) throw new Failure(Error.UNKNOWN_DELIVERY);
        ArrayList<Message> pending = new ArrayList<>();
        for (Tag key : selected) {
            Message value = unacked.remove(key);
            if (decision == Settlement.REQUEUE) {
                value.redelivered = true;
                pending.add(value);
            } else chargedBytes -= value.payload.length;
        }
        pending.sort(Comparator.comparingLong(Message::id));
        Collections.reverse(pending);
        for (Message message : pending) ready.addFirst(message);
        return selected.size();
    }
    public synchronized int closeChannel(Channel owner) {
        if (!closed.add(owner)) return 0;
        ArrayList<Message> pending = new ArrayList<>(forChannel(owner).values());
        forChannel(owner).clear();
        for (Message msg : pending) msg.redelivered = true;
        pending.sort(Comparator.comparingLong(Message::id));
        Collections.reverse(pending);
        for (Message msg : pending) ready.addFirst(msg);
        nextTag.remove(owner);
        return pending.size();
    }
    public synchronized void assertInvariants() {
        if (totalMessages() > maxMessages || chargedBytes > maxBytes)
            throw new AssertionError("quota exceeded");
        HashSet<Long> seen = new HashSet<>();
        long bytes = 0;
        for (Message message : ready) {
            if (!seen.add(message.id)) throw new AssertionError("duplicate ready ID");
            bytes += message.payload.length;
        }
        for (Message message : unacked.values()) {
            if (!seen.add(message.id)) throw new AssertionError("duplicate unsettled ID");
            bytes += message.payload.length;
        }
        if (bytes != chargedBytes) throw new AssertionError("bytes owned != charged");
    }
}
