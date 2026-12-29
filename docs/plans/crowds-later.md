# For later: many players in one place

29 December 2026. **Decided: not now.** Nothing here is built. It matters once a few
hundred players should meet in one place. All figures are estimates from reading the
code, with everybody moving and in view; nothing was measured.

## Everyone receives everyone, 20 times a second

`services/core/src/sim/view.rs`, `update_clients`. In each tick every player gets a list
of its own with everything that moves within the view distance, at full precision. So the
cost grows with the square of the crowd.

| Players in one place | For each client | Core to gateway | Per tick (50 ms are allowed) |
|---|---|---|---|
| 200 | 75 KB/s | 14 MB/s | 3 to 5 ms |
| 1000 | 370 KB/s | 360 MB/s | 80 to 120 ms |

In this order, and measured after each step:

1. Positions as small whole numbers from an origin: about half the bytes.
2. Who is far away is sent less often.
3. A budget of bytes for each client; who matters most to it comes first.
4. Each entity is encoded once per tick, not once per viewer.
5. The lists of the players are made on several threads.

This changes the protocol. The client shows others 100 ms late and expects five closing
repeats when somebody stops; both have to fit the lower rates.

## One full queue disconnects a whole gateway

`services/core/src/sim/outbox.rs` (`LINK_QUEUE`, 262,144 messages) and
`services/social/edge-link/src/lib.rs` (`OUTBOUND_CAPACITY`, 16,384). A message that does
not fit closes the link, and with it everybody on that gateway.

- **Game:** needs about 512 players who appear to each other in the same tick
  (512 x 511 messages). Not a case of today.
- **Chat:** a global message is one message for each listener. With 1000 players online
  17 of them that wait are enough, with 200 players 82.

Fix: one message with a list of receivers for chat; one combined message per player and
tick for the game; and drop or renew one player instead of the link.
