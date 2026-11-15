package dev.oreslang.runtime;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

/** Carrier-only check on exact source ActorRuntime.java. NOT compiled .atto. */
public final class ActorRuntimeSmoke {
    public static void main(String[] args) throws Exception {
        CountDownLatch bothEntered = new CountDownLatch(2);
        CountDownLatch bothCompleted = new CountDownLatch(2);
        AtomicBoolean invalid = new AtomicBoolean(false);
        AtomicInteger running = new AtomicInteger();
        AtomicBoolean overlapped = new AtomicBoolean(false);
        try (ActorRuntime runtime = new ActorRuntime(
                IsolatePolicy.developer(),
                new ActorRuntime.DispatcherConfig(2, 2, 64),
                ActorRuntime.TurnExecutor.direct())) {
            var first = runtime.<String>spawnShared(() -> (message, context) -> {
                if (!"a".equals(message)) invalid.set(true);
                if (running.incrementAndGet() == 2) overlapped.set(true);
                bothEntered.countDown();
                try {
                    if (!bothEntered.await(8, TimeUnit.SECONDS)) invalid.set(true);
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                    invalid.set(true);
                } finally {
                    running.decrementAndGet();
                    bothCompleted.countDown();
                }
            });
            var second = runtime.<String>spawnShared(() -> (message, context) -> {
                if (!"b".equals(message)) invalid.set(true);
                if (running.incrementAndGet() == 2) overlapped.set(true);
                bothEntered.countDown();
                try {
                    if (!bothEntered.await(8, TimeUnit.SECONDS)) invalid.set(true);
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                    invalid.set(true);
                } finally {
                    running.decrementAndGet();
                    bothCompleted.countDown();
                }
            });
            first.send("a");
            second.send("b");
            if (!bothCompleted.await(12, TimeUnit.SECONDS))
                throw new AssertionError("both real actor handlers did not settle");
            if (invalid.get() || !overlapped.get())
                throw new AssertionError("two independent actors failed to overlap");
            first.stop();
            second.stop();
            if (!first.awaitTermination(5, TimeUnit.SECONDS) ||
                !second.awaitTermination(5, TimeUnit.SECONDS))
                throw new AssertionError("actor retirement did not finish");
            if (first.failure().isPresent() || second.failure().isPresent())
                throw new AssertionError("actor handler failed");
        }
        System.out.println("REAL_JAVA_ACTOR_HOST_OVERLAP=PASS");
        System.out.println("COMPILED_ATTO_GUEST=NOT_EXECUTED");
        System.out.println("INTRA_ACTOR_PARALLEL_RECEIVERS=NOT_EXECUTED");
    }
}
