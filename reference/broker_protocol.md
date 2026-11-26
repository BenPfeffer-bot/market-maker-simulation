# Prices given to a broker

How the simulator models what happens between a price given to a broker and the market seeing it. The magnitudes (how near, how old, how long) are placeholders, listed in [assumptions.md](assumptions.md) ("Check protocol" and the rows after it).

The trader sees prices, never who placed them.

## Check / repeat / spin

An offer rests on 10y. A trader says "10y 245 bid" to a broker. Before opening it, the broker asks the offerer: "bid on the 10y, still there?"

- No answer: the offer is killed, the bid is opened to the market.
- "repeat": the offerer keeps the offer and does not sell there. The broker tells the bidder "repeat". The bidder answers that the bid was only for that offer (nothing is shown), or "spin" (the bid is opened to the market).
- The offerer may also deal ("yours").
