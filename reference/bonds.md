# Linkers, breakevens and iotas: a reading guide

Every number below is on the opening sheet of 3 March 2026: real terms, **made-up levels** (`scenarios/2026-03-03/bonds.toml`). Settlement is 5 March.

## A linker in four steps

Germany 0.10% real, 15 April 2033.

1. **Reference index** of 5 March: December's HICP ex-tobacco 128.91, and 4/31 of the way to January's 128.15: 128.81194. Three months late, and January is low.
2. **Index ratio**: 128.81194 / 104.475 (its base, February 2021) = 1.23295. Truncated at the sixth decimal, rounded at the fifth.
3. **Real price** 93.920 clean, 0.089 accrued; real yield 0.989%. The bond is a small-coupon real bond of seven years, nothing more.
4. **Cash**: (93.920 + 0.089) × 1.23295 = 115.909 per 100 of face. That is what the buyer pays.

At maturity it repays 100 × the ratio of that day, **and at least 100**: the floor is on the redemption alone. It bites if prices fall by 19% from here to 2033, so the sheet gives it no value beyond the intrinsic, which is nil.

## The breakeven, raw and adjusted

The comparator, Germany 2.30% February 2033, yields 2.722%. Cash breakeven: 2.722 − 0.989 = **173 bp**.

It repays on the reference of 15 April, half-way between January and February: the two lowest months of the year for this index. The holder is paid on a low month, so the real yield is higher for that reason alone. Take the season out: real yield 0.914%, breakeven **181 bp**. Two linkers of different months compare on the adjusted one only. The effect fades with time: 13 bp for April 2030, 8 for April 2033.

## The iota

The inflation swap over the very same references is at 199 bp. Swap less cash: **25 bp**. Inflation is cheaper in bonds than in swaps.

The same thing seen from the bond: swap every flow into €STR. The linker then pays 36.7 bp over the curve, its comparator 12.7: the linker is cheaper by 24.0. **Iota = z-spread of the linker − z-spread of the comparator = +24**. The one left over is the maturity: the two bonds are two months apart.

- Positive iota: buy the linker, pay away its flows in a swap, finance it with the comparator: you keep 24 bp a year, if you can hold it.
- It is not free: it pays for balance sheet, for repo, and for the day it goes to 40.
- **Beware of the convention.** In proceeds asset swaps the same iota is 27.4; for France 2047 it is 80.7 against 24.6 in z-spreads. The price of a long linker moves more than its comparator's for one year of spread: part of the credit of the issuer dresses up as an iota.

## Carry

A linker bought on 5 March and sold on 7 April earns the index between the two: from December's reference to that of January and February. January fell by 0.6%, so the ratio goes from 1.23295 to 1.22763. Financed at 2.07%, the breakeven **loses 8.5 bp** of yield in a month: it has to rise by as much for its holder to be flat. From the April reference on, the index rises: carry turns. This is why a breakeven is never bought "because it is low" in February without looking at the calendar.

## What moves what

| | Nominal yield | Real yield | Cash breakeven | Iota |
|---|---|---|---|---|
| Brent or the flash surprises upward, swaps +2 bp | +1 | −1 | +2 | 0 |
| A client buys swaps, swaps +2 bp, no news | 0 | −1.5 | +1.5 | +0.5 |

These shares are placeholders (`reference/assumptions.md`). In the second case the linker has become cheap against the swap: that is the trade of the RV fund.

## France: two indices

OATi 2036 is on the French CPI, OAT€i 2036 on the euro area's. Same issuer, same comparator: their breakevens differ (180 against 199) by the French inflation the market expects below the euro area's. Compare them on their own swaps, or on iota.

## Flies and forwards

France 29-36-47 on adjusted breakevens: 2 × 192.4 − 206.0 − 197.2 = **−18 bp**; the belly is low. The forward from 2029 to 2036: 187 bp, compounded so that three years at 206 and then 187 to 2036 make 192.
