import java.util.Arrays;

/**
 * Deterministic Java-only cross-language classic queue contract.
 * Comparable to the Rust model, not a test of AMQP TCP or Atto execution.
 */
public final class ClassicQueueReferenceTest {
    private static int checks;
    private static void ok(boolean condition, String reason) {
        if (!condition) throw new AssertionError(reason);
        checks++;
    }
    private static ClassicQueueReference.Channel ch(long id, long incarnation) {
        return new ClassicQueueReference.Channel(1, id, 1, incarnation);
    }
    @FunctionalInterface private interface Checked { void run() throws Exception; }
    private static void fails(Checked action, ClassicQueueReference.Error want) throws Exception {
        try { action.run(); }
        catch (ClassicQueueReference.Failure failure) {
            ok(failure.kind == want, "expected " + want + " got " + failure.kind);
            return;
        }
        throw new AssertionError("must fail with " + want);
    }
    private static void manyClients() throws Exception {
        var q = new ClassicQueueReference(10_000, 1024 * 1024);
        for (int i = 0; i < 512; i++) q.publish(new byte[] {42});
        for (int i = 1; i <= 256; i++) {
            var got = q.reserve(ch(i, 1), 2, false);
            ok(got.tag() == 1 && got.message().id() == i, "FIFO per client");
        }
        for (int i = 1; i <= 256; i++)
            ok(q.reserve(ch(i, 1), 1, false) == null, "prefetch isolated");
        ok(q.unsettled() == 256, "256 messages outstanding");
        for (int i = 1; i <= 256; i += 2)
            ok(q.settle(ch(i, 1), 0, true, ClassicQueueReference.Settlement.ACK) == 1,
                    "multiple-ACK zero applies only to this channel");
        for (int i = 2; i <= 256; i += 2)
            ok(q.settle(ch(i, 1), 1, false, ClassicQueueReference.Settlement.REQUEUE) == 1,
                    "requeue is bounded to owner");
        ok(q.unsettled() == 0 && q.ready() == 384,
                "ACK frees, NACK requeues without duplication");
        q.assertInvariants();
    }
    private static void closeAndOwnership() throws Exception {
        var q = new ClassicQueueReference(10, 1024);
        byte[] caller = {1, 2, 3};
        q.publish(caller);
        caller[0] = 99;
        q.publish(new byte[] {4});
        var original = ch(9, 1);
        var other = ch(10, 1);
        var first = q.reserve(original, 1, false);
        var second = q.reserve(other, 1, false);
        ok(Arrays.equals(first.message().payload(), new byte[] {1, 2, 3}),
                "publication clones input");
        byte[] delivery = first.message().payload();
        delivery[0] = 77;
        ok(q.closeChannel(original) == 1, "close redelivers one");
        fails(() -> q.settle(original, first.tag(), false, ClassicQueueReference.Settlement.ACK),
                ClassicQueueReference.Error.CLOSED_CHANNEL);
        var reopen = q.reserve(ch(9, 2), 1, false);
        ok(reopen.message().id() == first.message().id()
                && reopen.message().redelivered(), "requeued oldest first");
        ok(Arrays.equals(reopen.message().payload(), new byte[] {1, 2, 3}),
                "delivered snapshot cannot mutate owned record");
        ok(q.settle(other, second.tag(), false, ClassicQueueReference.Settlement.ACK) == 1,
                "foreign client settles its own tag");
        ok(q.settle(ch(9, 2), 0, true, ClassicQueueReference.Settlement.ACK) == 1,
                "reopened channel settles redelivered record");
        ok(q.totalMessages() == 0 && q.chargedBytes() == 0, "owned bytes reclaimed");
        q.assertInvariants();
    }
    private static void quotaAndNoack() throws Exception {
        var q = new ClassicQueueReference(2, 5);
        ok(q.publish(new byte[] {1, 2, 3}) == 1, "first ID");
        fails(() -> q.publish(new byte[] {4, 5, 6}),
                ClassicQueueReference.Error.QUOTA_EXCEEDED);
        ok(q.publish(new byte[] {4, 5}) == 2, "quota failure did not advance ID");
        fails(() -> q.publish(new byte[0]), ClassicQueueReference.Error.QUOTA_EXCEEDED);
        ok(q.reserve(ch(1, 1), 0, true) != null, "automatic ACK consumes ready");
        ok(q.chargedBytes() == 2, "noack returns charged bytes");
        var manual = q.reserve(ch(1, 1), 0, false);
        ok(manual != null, "manual ACK unacked");
        fails(() -> q.settle(ch(2, 1), 1, false, ClassicQueueReference.Settlement.ACK),
                ClassicQueueReference.Error.UNKNOWN_DELIVERY);
        ok(q.settle(ch(1, 1), manual.tag(), false, ClassicQueueReference.Settlement.ACK) == 1,
                "manual ACK resolves");
        q.assertInvariants();
    }
    public static void main(String[] args) throws Exception {
        manyClients();
        closeAndOwnership();
        quotaAndNoack();
        System.out.println("RMQ_JAVA_CLASSIC_MODEL=PASS checks=" + checks
                + " ATTO_GUEST=NOT_EXECUTED AMQP_TCP=NOT_EXECUTED");
    }
}
