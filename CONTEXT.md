# EUR inflation desk

The language of a Paris EUR inflation desk as the simulator models it: dealers quote HICPxT zero-coupon swaps to clients and to each other through an interdealer broker, around macro prints.

## Parties

**Player**:
The human trader: one of the dealers, quoting clients and trading on the IDB.
_Avoid_: user, trader (ambiguous)

**Dealer**:
A bank trader who makes prices on the IDB and answers client RFQs; the player is one of them.
_Avoid_: client (a broker calls dealers its clients; here that word is reserved), market maker

**Bank**:
The institution a dealer trades for, by name and code; its limits are its trader's. The player chooses one, the five others are the dealers. It is fictional, or has the public name of a real bank; what it does is fictional either way, and tied to no name.
_Avoid_: firm, house

**Game**:
What the player sets up and plays: a name, a bank, hours of play, a pace, options, a seed.
_Avoid_: match, run

**Hours of play**:
The part of the day the player is at the desk: the market opens with the day and runs without the player until then, and the close at their end is a real one.
_Avoid_: window (an OS window), slot

**Temperament**:
How a bank's trader behaves: width, pace of requotes, aggressiveness, willingness to lean.
_Avoid_: personality, persona (a broker's)

**Belief**:
What a trader thinks another one, or all of them together (the market), is long or short, and how surely. It is never shown during the session.
_Avoid_: estimate, guess

**Client**:
An end customer (LDI, insurer, macro fund, RV fund, corporate) who asks dealers for a price by RFQ.
_Avoid_: customer, counterparty

**Broker**:
The interdealer intermediary who shows dealers' prices and calls them on the squawk.
_Avoid_: IDB (the venue), voice

**Head of desk (HoD)**:
The player's manager, who sends instructions and warnings.

## Venues and prices

**IDB**:
The interdealer broker screen where dealers post bids and offers and trade with each other.
_Avoid_: exchange, book

**RFQ**:
A client's request for a price from a panel of dealers, answered within a deadline. A print before the deadline cancels it: the quotes are **withdrawn** and it ends **cancelled at the print**, which is not a "no trade".

**Bid / Offer**:
The price a dealer pays / receives for inflation; said in English in both languages, or acheteur / vendeur in French.
_Avoid_: paid / given, buy price / sell price

**Two-way**:
A bid and an offer given together on one instrument.
_Avoid_: run (a run is a list of two-ways over several tenors), quote

**Eighth**:
The tick: one eighth of a basis point. Outright prices are written in bp, with three decimals: 208.750.
_Avoid_: tick size, 0.125

**Figure**:
The rate without the fraction, said in full (196 ¾ bp → "un quatre-vingt-seize trois quarts").
_Avoid_: handle, big figure

**Cover**:
The second-best quote on an RFQ, shown only to the winning dealer.

**Done away**:
An RFQ the player lost to another dealer.

## Broker calls

**Call**:
What the broker says on the squawk about a price or a trade.
_Avoid_: announcement, phrase, message

**Squawk**:
The broker's voice line to the desk, mirrored as text.

**Persona**:
A broker's way of calling prices: language and word habits.
_Avoid_: voice (that is the synthesized sound)

**Improve**:
A bid moving up or an offer moving down ("l'offre s'améliore").
_Avoid_: tighten

**Back off**:
A bid moving down or an offer moving up ("le bid recule").
_Avoid_: widen, fade

**Pulled**:
A price withdrawn, leaving that side empty.

**Lifted**:
An offer traded against by a buyer ("on se fait lever").
_Avoid_: paid, taken

**Hit**:
A bid traded against by a seller ("on se fait taper").
_Avoid_: given, sold

**Mine / Yours**:
What a trader says to take a called price: mine = I buy (lift), yours = I sell (hit). Never part of a call.

## Prices given to a broker

**Show**:
A price given to a broker by voice or message, who checks before opening it.
_Avoid_: quote, order (it is one once opened)

**Open**:
To put a shown price on the screen, for everyone.
_Avoid_: post (a price the trader puts there directly), publish

**Firm**:
A price opened after a check, for ten seconds: its owner neither pulls nor worsens it. It may be dealt or improved. Neither a headline nor a breach of the player's risk limits frees it.
_Avoid_: hold (a dealer's own choice to leave a price alone)

**Check**:
The broker asking the owner of the best opposite order if it is still there, at the shown price. Neither side learns who the other is. Only a price of at least a clip starts one, and at most one every five minutes per party, instrument and side; any other is opened at once and kills nothing. A dealer answering its own killed order is asked beyond that, once.

**Order of arrival**:
Prices that need a check wait for the one before them on the same instrument and side, first come first checked. A price that needs none, or comes too soon after the last check, is opened at once, ahead of those that wait; so a price waits only behind another party's check, or behind a dealer's own when it answers its killed order.

**Deal**:
The owner's answer that trades at the shown price, for the smaller size.

**Repeat**:
The owner's answer that keeps its order and does not trade there; the broker tells the other side "repeat".
_Avoid_: refuse, pass (an RFQ's)

**Private / Spin**:
After a repeat: the price was only for that order and is not shown / the price is opened to everyone.

**Killed**:
Of an order whose owner did not answer a check in time: cancelled by the broker.
_Avoid_: pulled (by its owner)

**Withdraw**:
To take back a price given to a broker and not shown yet.

## Spreads

**Spread**:
A ZC swap against another: the long tenor's rate less the short one's, in bp. Buying it is a steepener: long inflation in the long tenor, short in the short one.
_Avoid_: curve, box; spread for a bid/offer width (say width)

**Leg**:
One of the two outright swaps a spread trade leaves in the books.

**Package**:
A spread trade as a whole: both legs at once, at one price. It counts as one, in the size of its long leg; its legs are neither trades nor volume of their own.
_Avoid_: combo

**Implied price**:
What a spread costs by trading its legs on the outright screens: the long tenor's offer less the short one's bid to buy it.
_Avoid_: synthetic, theoretical

**Rich**:
Of a resting spread price: better to trade against than the implied price.

**Linked orders**:
Orders of one dealer in several books that share one size: when one trades, the others that would add to the same risk shrink by as much. A dealer's budget is what they share, one clip of risk per tenor and direction.
_Avoid_: pulled (that is a whole side gone), implied orders

## Market events

**Flash**:
The euro-area flash HICP release, the day's main print.

**Print**:
A scheduled macro release with its actual, consensus and prior.

**Macro print**:
A print other than the flash that moves the curve, with the option `macro` on: a national or final HICP, the FR CPI, producer prices, wages, a PMI, the ECB, US CPI, oil stocks. Its surprise is weighed against the usual surprise of its kind.
_Avoid_: data point, indicator (a calendar row that moves nothing)

**Effective consensus**:
The consensus of the flash once the national flashes of the same month out that day are counted: the consensus plus the part of each national surprise the flash is expected to repeat. The flash's surprise is measured from it.
_Avoid_: adjusted consensus, whisper number

**Read-across**:
What a national flash says about the euro-area flash of the same month, before it prints. It counts once: what the national print moved, the flash no longer moves.
_Avoid_: spillover (one market's move into another)

## Limits

**Limit**:
A cap on the player's risk: the DV01 of each bucket, the total DV01, and the stop-loss.
_Avoid_: raw keys (`dv01_30y`; say "30y DV01")

**Usage**:
Risk as a share of its limit; 100% is the limit.
_Avoid_: utilisation, consumption

**Warning**:
A usage reaching the warning level from below (coming back from a breach is not one), or an instruction of the head of desk. The first one of the day, of either kind, is the **first warning**, from which the debrief measures the PnL given up.
_Avoid_: alert

**Breach**:
A usage reaching 100%.
_Avoid_: violation, excess

**Stop-out**:
A breach of the stop-loss: reduce-only for the rest of the day.

**Held at the print**:
The DV01 the player carries just before a print, without what trades in the same second.

## PnL

**PnL**:
The official one: the book marked at the IDB mid of the others' prices.
_Avoid_: P&L at fair (the fair is hidden)

**Exit PnL**:
What the PnL would be if every position were closed at once: at the opposite touch, less what closing would move the market by.
_Avoid_: liquidation value

## Quote-driven market

**Opinion**:
What a dealer or a client thinks the curve is worth, its own. Nobody reads another's; there is no true level they would be readings of. Hidden during the session.
_Avoid_: fair, true price, belief (what one thinks others hold)

**Broker's curve**:
The mids that fit a broker's live prices, outrights and packages; where there are none, its last level moved by what the composite moves.
_Avoid_: run (a list of two-ways)

**Composite**:
The published robust average of the brokers' curves, shown as COMPOSITE; the books are marked at it without the player's live prices.
_Avoid_: fair, fixing, true mid

**Dispersion**:
How far apart the dealers' opinions are, in bp; shown in the debrief only.

## Auctions

**Auction**:
A broker's matching session on one segment: the mids are frozen and dealers post anonymous interests that trade at them.
_Avoid_: government auction, tap (bond supply, in the macro calendar), matching (alone)

**Segment**:
What an auction covers: swaps, nominals, fixings or IL bonds.

**Frozen mid**:
The mid of an instrument when the auction opens, the only price it trades at there.
_Avoid_: fixing, reference price

**Interest**:
An anonymous buying or selling size resting in an auction at the frozen mid; posted, replaced or pulled.
_Avoid_: order (on the IDB), indication

**Flashing**:
An instrument on which at least one interest rests; its mid pulses for everyone, side and size unknown.
_Avoid_: flash (the HICP print)

**Testing**:
Posting a small interest on a flashing instrument to learn which side rests: if it trades the other side was there, if not the same side is. It may trade.
_Avoid_: pinging, fishing

## Book

**Line**:
One instrument of the player's book, with everything traded in it: outrights, legs of packages, auctions, RFQs, prices given to brokers.
_Avoid_: position (the size held in it), row

**Average entry**:
The average price of what is open in a line. Adding moves it, closing does not; it starts again when the line is flat or changes sign.
_Avoid_: cost, strike (a swap's own fixed rate)

**Realised / Open PnL**:
What the closed part of a line made against its average entry / what is left would make at the mark. They add up to the PnL.
_Avoid_: locked PnL, latent PnL

**Open risk**:
The DV01 of a trade that nothing has closed in its line or hedged in another.
_Avoid_: naked, residual

**Slope / Curvature**:
What the book makes for +1 bp of the 2s30s spread / of the 2s10s30s fly, the rest unchanged.
_Avoid_: twist, butterfly exposure

**Roll-down**:
What a line makes in a day if the quotes stay the same by tenor while it gets shorter, beyond its carry.
_Avoid_: theta

## Mathematics of the curve

**Fly**:
Two times the belly's rate less the two wings', in bp: whether the middle is dear against its neighbours. Its size is the notional of the belly.
_Avoid_: butterfly, curvature (alone)

**Forward**:
The rate of a future period that two tenors imply together, compounded: `AyNy` starts in A years and lasts N.
_Avoid_: forward curve

**Chain**:
Several live quotes traded together that give a price of something else: each link trades the DV01 that takes a tenor away.
_Avoid_: path, route, combo

**Legging**:
Doing a package one leg after the other, and the same on the way out.
_Avoid_: splitting

**Leg risk**:
What is carried between the first leg of a package and the last: the whole DV01 of what is done.
_Avoid_: execution risk


## Government bonds

**Linker**:
A government bond whose coupons and redemption follow a price index: OAT€i, OATi, Bund€i, BTP€i, Bono€i. Quoted in real price or real yield.
_Avoid_: inflation bond, ILB

**Index ratio**:
The daily reference index of a date over that of the linker's dated date: what its real amounts are multiplied by. Never below one at redemption.
_Avoid_: indexation coefficient

**Real yield**:
The yield of a linker on its real price and real flows; seasonally adjusted when the effect of the months of settlement and maturity is taken out.

**Comparator**:
The nominal bond of the same issuer and about the same maturity a linker is measured against.
_Avoid_: benchmark

**Cash breakeven**:
The comparator's yield less the linker's real yield. Buying it is long the linker and short the comparator.
_Avoid_: breakeven alone (it is also the price from which a trade pays)

**Asset swap**:
A bond whose flows are swapped for €STR plus a spread; par or proceeds say on which notional.

**Z-spread**:
What is added to every zero rate for a bond's flows to be worth its price.

**Iota**:
The linker's z-spread less its comparator's: the inflation swap breakeven less the cash breakeven. Positive when the linker is cheap.
_Avoid_: bond/swap basis

## What brokers say

**Colour**:
What a broker tells a trader who asks about a tenor: which side trades, where, roughly how much, how many are behind it, whether there is more, that it is asked a lot. Only who is told hears it; it names nobody and gives no resting size.
_Avoid_: tip (the tutor's), rumour, news

**Chatter**:
What a broker says to everyone of its part of the curve as it happens, every line resting on events that everyone sees.
_Avoid_: call (a price or a trade on the squawk), colour

**Working an order**:
Of a price that comes back at the same level after it traded, more than once.
_Avoid_: iceberg

**Work-up**:
After a trade through a broker, more at the same price: the broker asks the two sides, then the others on either side, one at a time; volume is matched in order of arrival and the tape gets one line.
_Avoid_: auction, round

**Locked / Choice**:
Of the price of a work-up: it does not move / anyone may buy or sell there.

**Turn**:
When the broker asks a party how much more it wants in a work-up: a size, or "no".
_Avoid_: check (of a resting order)

**In**:
To ask to be the next asked in a work-up (`in`).
_Avoid_: join (a platform)

**Platform**:
An auction a broker plans in the day with a kind, a name, a window and a list of lines, to which traders are invited; only those who join see it. Dark: nothing of the interests is shown. Flashing: the lines with interest flash.
_Avoid_: venue, session (the trading day)

**Invitation**:
What a trader receives some minutes before a platform opens: accepted, declined or left unanswered.
_Avoid_: alert

**Window**:
The minutes during which a platform takes interests.
_Avoid_: session

**Platform line**:
What a platform trades at one frozen mid: an outright or a spread.
_Avoid_: row

**Pro-rata**:
Sharing an interest among those resting on the other side in proportion to their sizes.
_Avoid_: time priority (the auctions without platforms)

**Axe**:
An interest shown on the broker's board, anonymous and indicative: not an order.
_Avoid_: interest (it rests on a platform), show (a price given to a broker)

**Board**:
Where the broker lists the axes.
_Avoid_: screen (the IDB)

**Enquiry**:
A dealer's question on an axe, through the broker: a check at its price, or a request for one. The owner of the axe has the last word.
_Avoid_: RFQ (a client's)

## Information

**News wire**:
The public news of the day by the time each was public, each with its page; written by the game where it says synthetic.
_Avoid_: feed, headlines (the game's own, events of its stream)

**Desk talk**:
A synthetic line of the news wire, written for the game.
_Avoid_: colour (what a broker says of the flow), rumour

**Generated wire**:
Lines of the news wire the game writes from the day's prints and drivers, the same for the same seed: previews, results, recaps. Each cites only what is out by its time, and a preview gives the consensus, never the actual.
_Avoid_: desk talk (written by hand), feed

**Instrument sheet**:
The page of an index or a listed instrument: conventions, fixings, seasonality, dates.

**Beta**:
How much a rate moved for one unit of another thing, measured on changes of the session so far, with its error. The game's own parameters are not betas.
_Avoid_: sensitivity, DV01 (a risk of a position)

## Speaking to the brokers

**Push to talk**:
Giving a price or an order to a broker by voice: the microphone is open only while a key is held.
_Avoid_: dictation, voice command

**Read-back**:
What the broker says it has heard, in text and by voice, before anything is sent. The player confirms it within four seconds, or nothing is.
_Avoid_: confirmation (the player's answer), repeat (an answer to a check)
