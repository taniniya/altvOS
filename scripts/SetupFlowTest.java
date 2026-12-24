package com.altvos;

import java.util.HashSet;
import java.util.Set;

public final class SetupFlowTest extends SetupFlow {
    final Set<Integer> allowed = new HashSet<>();
    int saved, requested;
    boolean later, missing;

    @Override boolean complete(int step) { return allowed.contains(step); }
    @Override void save(int page, boolean deferred) { saved = page; later = deferred; }
    @Override void request(int step) {
        if (missing) throw new IllegalStateException();
        requested = step;
    }

    public static void main(String[] args) {
        SetupFlowTest flow = new SetupFlowTest();
        flow.restore(0, false);
        assert flow.state == LANGUAGE;
        flow.advance(PRIMARY);
        assert flow.state == INTRO;
        flow.advance(PRIMARY);
        assert flow.state == WIFI;
        flow.advance(PRIMARY);
        assert flow.state == WAITING && flow.requested == WIFI;
        flow.result();
        assert flow.state == DECLINED + WIFI;
        flow.allowed.add(BLUETOOTH);
        flow.advance(SKIP);
        assert flow.state == TV;
        flow.advance(LATER);
        assert flow.state == CLOSED && flow.later;
        flow.restore(flow.saved, flow.later);
        assert flow.state == CLOSED;
        flow.advance(REOPEN);
        assert flow.state == TV && !flow.later;
        flow.advance(PRIMARY);
        flow.allowed.add(TV);
        flow.result();
        assert flow.state == PHOTO;
        flow.advance(PRIMARY);
        flow.restore(flow.saved, flow.later);
        assert flow.state == PHOTO;
        flow.missing = true;
        flow.advance(PRIMARY);
        assert flow.state == DECLINED + PHOTO;
        flow.allowed.add(HOME);
        for (int step = PHOTO; step <= UPDATE; step++) {
            assert flow.state % 100 == step;
            flow.advance(SKIP);
        }
        assert flow.state == FINISH;
        flow.advance(PRIMARY);
        flow.restore(flow.saved, flow.later);
        assert flow.state == CLOSED;
        flow.advance(REOPEN);
        assert flow.state == LANGUAGE;
        flow.advance(PRIMARY);
        assert flow.state == INTRO;
        flow.allowed.remove(HOME);
        flow.restore(HOME, false);
        flow.missing = false;
        flow.advance(PRIMARY);
        assert flow.requested == HOME;
        flow.allowed.add(HOME);
        flow.result();
        assert flow.state == FINISH;
    }
}
