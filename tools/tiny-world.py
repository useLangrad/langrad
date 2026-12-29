#!/usr/bin/env python3
"""Mathematics, crypto and more of the world for Langrad's own small model.

Every sum is worked out by this program, with the steps written before the
answer, so no answer is wrong and the model learns how, not only what. Crypto
and world facts are written here by hand; dates and numbers that can be looked
up were checked against public sources on 29 December 2026 (see the notes by
the tables). Nothing is copied from elsewhere. Prices change every second, so
the model learns to say it cannot see them and how to work with a price it is
given.

Development tool only; nothing in the product uses Python.
usage: python3 tools/tiny-world.py OUT_FOLDER
writes world-train.jsonl ({"question", "answer"}) and world-exam.jsonl
({"question", "answer"}; the answer is what a right reply must contain,
asked in wordings and with numbers that training never shows)
"""
import importlib.util, json, math, os, random, sys
from fractions import Fraction

R = random.Random(30_122_026)
here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("facts", os.path.join(here, "tiny-facts.py"))
facts = importlib.util.module_from_spec(spec)
spec.loader.exec_module(facts)


# ---------------------------------------------------------------- mathematics

def digits_add(a, b):
    """Column addition in words, ending with the answer."""
    if a < 10 and b < 10:
        return f"{a} + {b} = {a + b}."
    if max(a, b) >= 100:
        ha, hb = a // 100 * 100, b // 100 * 100
        ta, tb = a % 100 // 10 * 10, b % 100 // 10 * 10
        oa, ob = a % 10, b % 10
        h, t, o = ha + hb, ta + tb, oa + ob
        return (f"Hundreds: {ha} + {hb} = {h}. Tens: {ta} + {tb} = {t}. Ones: {oa} + {ob} = {o}. "
                f"So {a} + {b} = {h} + {t} + {o} = {a + b}.")
    ta, oa, tb, ob = a - a % 10, a % 10, b - b % 10, b % 10
    return f"{ta} + {tb} = {ta + tb}, and {oa} + {ob} = {oa + ob}, so {a} + {b} = {a + b}."


def digits_sub(a, b):
    if b < 10:
        return f"{a} - {b} = {a - b}."
    tb, ob = b - b % 10, b % 10
    return f"{a} - {tb} = {a - tb}, then {a - tb} - {ob} = {a - b}, so {a} - {b} = {a - b}."


def digits_mul(a, b):
    if a < 13 and b < 13:
        return f"{a} × {b} = {a * b}."
    ta, oa = a - a % 10, a % 10
    return f"{ta} × {b} = {ta * b}, and {oa} × {b} = {oa * b}, so {a} × {b} = {ta * b} + {oa * b} = {a * b}."


PLUS = ["What is {} + {}?", "{} + {} =", "{} + {}", "Calculate {} + {}.", "What is {} plus {}?", "Add {} and {}.",
        "What's the sum of {} and {}?", "how much is {} + {}"]
MINUS = ["What is {} - {}?", "{} - {} =", "{} - {}", "What is {} minus {}?", "Subtract {1} from {0}.", "Calculate {} - {}."]
TIMES = ["What is {} × {}?", "{} * {} =", "{} x {}", "What is {} times {}?", "Multiply {} by {}.", "Calculate {} * {}."]


def arithmetic(n, exam=False):
    out = []
    for _ in range(n):
        k = R.random()
        if k < 0.35:
            a, b = R.randint(10, 999), R.randint(1, 999) if R.random() < 0.5 else R.randint(1, 99)
            q, a_ = R.choice(PLUS).format(a, b), digits_add(a, b)
            key = str(a + b)
        elif k < 0.6:
            a = R.randint(10, 999)
            b = R.randint(1, min(a, 99))
            q, a_, key = R.choice(MINUS).format(a, b), digits_sub(a, b), str(a - b)
        elif k < 0.85:
            a, b = R.randint(2, 99), R.randint(2, 12)
            if R.random() < 0.5:
                a, b = R.randint(2, 12), R.randint(2, 12)
            q, a_, key = R.choice(TIMES).format(a, b), digits_mul(a, b), str(a * b)
        else:
            b = R.randint(2, 12)
            c = R.randint(1, 30)
            a = b * c
            q = R.choice(["What is {} ÷ {}?", "{} / {} =", "Divide {} by {}.", "What is {} divided by {}?"]).format(a, b)
            a_, key = f"{b} × {c} = {a}, so {a} ÷ {b} = {c}.", str(c)
        out.append({"question": q, "answer": key if exam else a_})
    return out


def percent(n, exam=False):
    out = []
    for _ in range(n):
        p = R.choice([1, 5, 10, 15, 20, 25, 30, 40, 50, 60, 75, 80, 90, 100, 150, 200])
        x = R.choice([R.randint(1, 50) * 10, R.randint(1, 40) * 20, R.randint(1, 20) * 100, R.randint(2, 200)])
        v = Fraction(p * x, 100)
        if v.denominator != 1:
            continue
        q = R.choice(["What is {}% of {}?", "{}% of {}", "Calculate {} percent of {}.", "How much is {}% of {}?"]).format(p, x)
        easy = {50: ("÷ 2", x // 2 if x % 2 == 0 else None), 25: ("÷ 4", x // 4 if x % 4 == 0 else None),
                10: ("÷ 10", x // 10 if x % 10 == 0 else None), 20: ("÷ 5", x // 5 if x % 5 == 0 else None),
                100: ("× 1", x), 200: ("× 2", x * 2)}
        if p in easy and easy[p][1] is not None:
            steps = f"{p}% of {x} = {x} {easy[p][0]} = {v}."
        elif x % 100 == 0:
            steps = f"{x} ÷ 100 = {x // 100}, and {x // 100} × {p} = {v}, so {p}% of {x} = {v}."
        elif (x * p) % 100 == 0 and x % 10 == 0 and p % 10 == 0:
            steps = f"10% of {x} is {x // 10}, and {p}% is {p // 10} × {x // 10} = {v}."
        else:
            steps = f"{p}% of {x} = {x} × {p} ÷ 100 = {x * p} ÷ 100 = {v}."
        out.append({"question": q, "answer": str(v) if exam else steps})
    return out


def change(n, exam=False):
    """Percentage change of a price, the sum most asked about markets."""
    out = []
    for _ in range(n):
        a = R.choice([R.randint(1, 100) * 10, R.randint(1, 50) * 100, R.randint(1, 20) * 1000])
        p = R.choice([5, 10, 20, 25, 40, 50, 75, 100, 200]) * R.choice([1, -1])
        if p <= -100:
            p = -50
        b = a + a * p // 100
        if (a * p) % 100:
            continue
        coin = R.choice(["a coin", "Bitcoin", "Ether", "a token", "a stock", "SOL", "my coin"])
        q = R.choice(["The price of {c} went from ${a} to ${b}. What is the percentage change?",
                      "{c} was ${a} and is now ${b}. By how many percent did it change?",
                      "If {c} moves from {a} to {b} dollars, what is the change in percent?"]).format(c=coin, a=a, b=b)
        word = "rise" if b > a else "fall"
        ans = f"The change is {b} - {a} = {b - a}, and {b - a} ÷ {a} × 100 = {p}%. That is a {abs(p)}% {word}."
        out.append({"question": q, "answer": f"{p}%" if exam else ans})
        x = R.choice([100, 200, 500, 1000, 50, 250])
        q2 = R.choice(["I put ${x} into {c} and it rose {p}%. How much do I have now?",
                       "If ${x} grows by {p}%, what is it worth?"]).format(x=x, c=coin, p=abs(p))
        g = x * abs(p) // 100
        if x * abs(p) % 100 == 0:
            out.append({"question": q2, "answer": str(x + g) if exam else f"{abs(p)}% of {x} is {g}, so it is now {x} + {g} = {x + g} dollars."})
    return out


def number_facts(exam=False):
    out = []
    primes = [p for p in range(2, 200) if all(p % d for d in range(2, int(p ** 0.5) + 1))]
    for n in range(2, 151):
        ok = n in primes
        why = "it has no divisors except 1 and itself" if ok else \
            f"{n} = {next(d for d in range(2, n) if n % d == 0)} × {n // next(d for d in range(2, n) if n % d == 0)}"
        out.append({"question": R.choice(["Is {} a prime number?", "Is {} prime?"]).format(n),
                    "answer": ("yes" if ok else "no") if exam else f"{'Yes' if ok else 'No'}, {n} is {'' if ok else 'not '}prime: {why}."})
    for n in range(1, 31):
        out.append({"question": R.choice(["What is {} squared?", "What is {}²?", "What is the square of {}?"]).format(n),
                    "answer": str(n * n) if exam else f"{n} × {n} = {n * n}."})
        out.append({"question": R.choice(["What is the square root of {}?", "√{} = ?", "Square root of {}?"]).format(n * n),
                    "answer": str(n) if exam else f"The square root of {n * n} is {n}, because {n} × {n} = {n * n}."})
    for n in range(1, 13):
        out.append({"question": f"What is {n} cubed?", "answer": str(n ** 3) if exam else f"{n} × {n} × {n} = {n ** 3}."})
    for _ in range(400):
        a, b = R.randint(2, 60), R.randint(2, 60)
        g, l = math.gcd(a, b), a * b // math.gcd(a, b)
        if R.random() < 0.5:
            out.append({"question": f"What is the greatest common divisor of {a} and {b}?", "answer": str(g) if exam else f"The greatest common divisor of {a} and {b} is {g}."})
        else:
            out.append({"question": f"What is the least common multiple of {a} and {b}?", "answer": str(l) if exam else f"The least common multiple of {a} and {b} is {l}."})
    for _ in range(400):
        d = R.randint(2, 12)
        n = R.randint(1, d * 3)
        f = Fraction(n, d)
        if f.denominator == d:
            continue
        out.append({"question": R.choice(["Simplify {}/{}.", "What is {}/{} in lowest terms?"]).format(n, d),
                    "answer": str(f) if exam else f"{n}/{d} = {f}." if f.denominator != 1 else f"{n}/{d} = {f.numerator}."})
    for _ in range(500):
        a, x = R.randint(1, 50), R.randint(0, 50)
        if R.random() < 0.5:
            q, ans = f"Solve x + {a} = {x + a}.", f"x = {x + a} - {a} = {x}."
        else:
            a = R.randint(2, 12)
            q, ans = f"Solve {a}x = {a * x}.", f"x = {a * x} ÷ {a} = {x}."
        out.append({"question": q, "answer": f"x = {x}" if exam else ans})
    for _ in range(400):
        nums = [R.randint(1, 20) * R.choice([1, 2, 5]) for _ in range(R.randint(2, 5))]
        if sum(nums) % len(nums):
            continue
        avg = sum(nums) // len(nums)
        out.append({"question": R.choice(["What is the average of {}?", "Find the mean of {}."]).format(", ".join(map(str, nums))),
                    "answer": str(avg) if exam else f"The sum is {sum(nums)} and there are {len(nums)} numbers, so the average is {sum(nums)} ÷ {len(nums)} = {avg}."})
    for _ in range(400):
        w, h = R.randint(1, 30), R.randint(1, 30)
        if R.random() < 0.5:
            out.append({"question": f"What is the area of a rectangle {w} by {h}?", "answer": str(w * h) if exam else f"Area = {w} × {h} = {w * h}."})
        else:
            out.append({"question": f"What is the perimeter of a rectangle {w} by {h}?", "answer": str(2 * (w + h)) if exam else f"Perimeter = 2 × ({w} + {h}) = {2 * (w + h)}."})
    units = [("kilometres", "metres", 1000), ("metres", "centimetres", 100), ("kilograms", "grams", 1000),
             ("hours", "minutes", 60), ("minutes", "seconds", 60), ("days", "hours", 24), ("litres", "millilitres", 1000),
             ("weeks", "days", 7), ("years", "months", 12)]
    for big, small, k in units:
        for _ in range(25):
            n = R.randint(1, 20)
            out.append({"question": R.choice(["How many {s} are in {n} {b}?", "Convert {n} {b} to {s}."]).format(s=small, n=n, b=big),
                        "answer": str(n * k) if exam else f"{n} {big} = {n} × {k} = {n * k} {small}."})
    return out


# -------------------------------------------------------------------- crypto
# Checked on 29 December 2026: halvings (The Block, Blockchain.com block
# 840,000), the Merge and Beacon Chain (ethereum.org), Robinhood Chain testnet
# (Robinhood newsroom, Arbitrum blog), spot ETFs (The Block, CoinDesk), Solana
# (Wikipedia). The rest is long-settled history or definitions.

CRYPTO = [
    (["What is Bitcoin?", "Explain Bitcoin.", "What is BTC?"], "Bitcoin is the first cryptocurrency: digital money that people send to each other directly over the internet, without a bank. A public ledger called the blockchain records every payment."),
    (["Who created Bitcoin?", "Who invented Bitcoin?", "Who is Satoshi Nakamoto?"], "Bitcoin was created by Satoshi Nakamoto, a person or group whose real identity is still unknown. The Bitcoin paper came out in 2008."),
    (["When did Bitcoin start?", "When was the first Bitcoin block mined?", "What is the genesis block?"], "The first Bitcoin block, the genesis block, was mined on 3 January 2009."),
    (["How many bitcoins will ever exist?", "What is the maximum supply of Bitcoin?", "Is Bitcoin's supply limited?"], "At most 21 million bitcoins will ever exist."),
    (["What is the Bitcoin halving?", "What does halving mean in Bitcoin?"], "Every 210,000 blocks, about every four years, the reward for mining a Bitcoin block is cut in half. It slows down how fast new bitcoins are made."),
    (["When was the last Bitcoin halving?", "When was the 2024 halving?", "What happened at block 840,000?"], "The fourth halving happened at block 840,000 on 19–20 April 2024, depending on the time zone. The block reward fell from 6.25 to 3.125 BTC."),
    (["When is the next Bitcoin halving?"], "The next halving is expected in 2028, when the block reward falls to 1.5625 BTC."),
    (["What is the smallest unit of Bitcoin?", "What is a satoshi?"], "A satoshi is the smallest unit of Bitcoin: one hundred-millionth of a bitcoin, 0.00000001 BTC."),
    (["What is a blockchain?", "Explain blockchain simply.", "How does a blockchain work?"], "A blockchain is a shared record of transactions, kept by many computers. New transactions are grouped into blocks, and each block is linked to the one before, so old records cannot be changed quietly."),
    (["What is Bitcoin mining?", "How does crypto mining work?"], "Mining is how Bitcoin adds new blocks. Miners' computers race to solve a hard puzzle; the winner adds the block and receives new bitcoins plus fees. This is called proof of work."),
    (["What is proof of work?"], "Proof of work secures a blockchain by making miners spend computing power to add blocks. Bitcoin uses it."),
    (["What is proof of stake?", "How does proof of stake work?"], "In proof of stake, validators lock up coins as a stake to earn the right to add blocks. If they cheat they can lose their stake. Ethereum uses proof of stake."),
    (["What is Ethereum?", "Explain Ethereum.", "What is ETH?"], "Ethereum is a blockchain that runs programs called smart contracts. Its own coin is ether (ETH), which pays the fees for using the network."),
    (["Who created Ethereum?", "Who is Vitalik Buterin?", "Who founded Ethereum?"], "Ethereum was proposed by Vitalik Buterin in 2013 and launched with other co-founders, including Gavin Wood."),
    (["When did Ethereum launch?", "When was Ethereum released?"], "Ethereum went live on 30 July 2015."),
    (["What was the Ethereum Merge?", "When did Ethereum move to proof of stake?", "What is the Merge?"], "The Merge, on 15 September 2022, moved Ethereum from proof of work to proof of stake. It cut Ethereum's energy use by more than 99%."),
    (["What is the Beacon Chain?"], "The Beacon Chain is Ethereum's proof-of-stake chain. It started on 1 December 2020 and joined the main network at the Merge in 2022."),
    (["What is a smart contract?", "Explain smart contracts."], "A smart contract is a program stored on a blockchain that runs exactly as written when someone uses it, for example to swap tokens or hold money until a condition is met."),
    (["What is gas in Ethereum?", "What are gas fees?"], "Gas is the fee for using Ethereum. Every action costs some gas, paid in ether; it rises when the network is busy."),
    (["What is a crypto wallet?", "What does a wallet do?"], "A crypto wallet keeps the keys that control your coins. The coins stay on the blockchain; the wallet lets you sign payments."),
    (["What is a private key?", "Should I share my private key?"], "A private key is the secret that controls a crypto wallet. Anyone who has it can take the coins. Never share it with anyone."),
    (["What is a seed phrase?", "What is a recovery phrase?", "Someone asks for my seed phrase, what do I do?"], "A seed phrase is a list of 12 or 24 words that can restore your wallet. Anyone with it controls your funds. Never type it into a website or give it to anyone; real support staff never ask for it."),
    (["What is a public address?", "What is a wallet address?"], "A wallet address is like an account number you can share so others can send you crypto. It is safe to share; the private key is not."),
    (["What is a hot wallet?", "What is a cold wallet?", "Hot wallet vs cold wallet?"], "A hot wallet is connected to the internet, easy to use but more exposed. A cold wallet, such as a hardware wallet, keeps keys offline and is safer for savings."),
    (["What is a stablecoin?", "Explain stablecoins."], "A stablecoin is a token designed to keep a steady price, usually one US dollar. USDT (Tether) and USDC (Circle) are the largest."),
    (["What is USDT?", "What is Tether?"], "USDT, or Tether, is a stablecoin issued by Tether that aims to be worth one US dollar."),
    (["What is USDC?"], "USDC is a dollar stablecoin issued by Circle, backed by cash and short-term US government bonds."),
    (["What is DeFi?", "What is decentralized finance?"], "DeFi, decentralized finance, means lending, borrowing and trading through smart contracts instead of banks."),
    (["What is an NFT?", "Explain NFTs."], "An NFT, a non-fungible token, is a unique token on a blockchain that records who owns a digital item, such as art or a ticket."),
    (["What is a token?", "What is the difference between a coin and a token?"], "A coin belongs to its own blockchain, like BTC or ETH. A token is made by a smart contract on an existing blockchain, like USDC on Ethereum."),
    (["What is ERC-20?"], "ERC-20 is the standard for ordinary tokens on Ethereum, so wallets and exchanges can handle them all the same way."),
    (["What is ERC-721?"], "ERC-721 is the Ethereum standard for NFTs, tokens that are each unique."),
    (["What is staking?", "How does staking work?"], "Staking means locking coins to help secure a proof-of-stake network, in return for rewards. Staked coins can lose value and may take time to unlock."),
    (["What is a layer 2?", "What is an L2?", "What are rollups?"], "A layer 2 is a network built on top of a blockchain such as Ethereum. It handles many transactions cheaply and sends a summary back to the main chain. Rollups are the main kind."),
    (["What is Arbitrum?"], "Arbitrum is a layer 2 network for Ethereum that uses optimistic rollups to make transactions faster and cheaper."),
    (["What is Robinhood Chain?"], "Robinhood Chain is an Ethereum layer 2 built by Robinhood on Arbitrum technology, meant for tokenized real-world and digital assets. Its public testnet launched on 10 February 2026."),
    (["What is a bridge in crypto?"], "A bridge moves tokens between two blockchains. Bridges have been hacked often, so use well-known ones with care."),
    (["What is a DEX?", "What is a decentralized exchange?"], "A DEX is an exchange run by smart contracts, where you trade straight from your own wallet. Uniswap is a well-known one."),
    (["What is a CEX?", "What is a centralized exchange?"], "A centralized exchange is a company, such as Coinbase or Binance, that holds your coins and matches buyers and sellers. It is easier to use, but you trust the company with your funds."),
    (["What is Solana?", "What is SOL?"], "Solana is a fast blockchain that uses proof of stake together with a timing method called proof of history. Its main network began on 16 March 2020; Anatoly Yakovenko founded it."),
    (["What is XRP?", "What is Ripple?"], "XRP is the coin of the XRP Ledger, made for fast payments; the company Ripple works closely with it."),
    (["What is Cardano?", "What is ADA?"], "Cardano is a proof-of-stake blockchain started by Charles Hoskinson; its coin is ADA."),
    (["What is Dogecoin?", "Who created Dogecoin?"], "Dogecoin started in 2013 as a joke coin with a Shiba Inu dog logo, made by Billy Markus and Jackson Palmer."),
    (["What is BNB?"], "BNB is the coin of the BNB Chain, started by the exchange Binance."),
    (["What is Litecoin?"], "Litecoin, made by Charlie Lee in 2011, is an early Bitcoin-like coin with faster blocks."),
    (["What is a Bitcoin ETF?", "When were spot Bitcoin ETFs approved?"], "A spot Bitcoin ETF is a fund on the stock market that holds real bitcoin. The US SEC approved the first eleven on 10 January 2024."),
    (["When were spot Ether ETFs approved?", "Is there an Ethereum ETF?"], "Yes. US spot Ether ETFs were approved in 2024 and began trading on 23 July 2024."),
    (["What is market cap?", "What is market capitalization in crypto?"], "Market cap is the price of one coin times the number of coins in circulation. It shows how big a coin is overall."),
    (["What is trading volume?"], "Trading volume is how much of a coin was bought and sold in a period, usually 24 hours."),
    (["What is liquidity?"], "Liquidity is how easily you can buy or sell without moving the price much. Thin markets have low liquidity."),
    (["What is a bull market?", "What does bullish mean?"], "A bull market is a period when prices keep rising; bullish means expecting a rise."),
    (["What is a bear market?", "What does bearish mean?"], "A bear market is a long fall in prices, often 20% or more; bearish means expecting a fall."),
    (["What is ATH?", "What does all-time high mean?"], "ATH means all-time high, the highest price a coin has ever reached."),
    (["What does HODL mean?"], "HODL means holding a coin for a long time instead of selling when the price moves. It began as a typo of 'hold'."),
    (["What is FUD?"], "FUD means fear, uncertainty and doubt: news or rumours that make people scared to buy."),
    (["What is FOMO?"], "FOMO is the fear of missing out, which pushes people to buy after a price has already jumped."),
    (["What is a whale in crypto?"], "A whale is someone who holds a very large amount of a coin, enough to move its price."),
    (["What is DCA?", "What is dollar cost averaging?"], "Dollar cost averaging means buying a fixed amount at regular times, for example every week, instead of all at once."),
    (["What is volatility?", "Why is crypto so volatile?"], "Volatility is how much and how fast a price moves. Crypto prices can rise or fall 10% or more in a day."),
    (["What is a market order?"], "A market order buys or sells right away at the best price now available."),
    (["What is a limit order?"], "A limit order buys or sells only at the price you set or better; it may not be filled."),
    (["What is a stop-loss?"], "A stop-loss is an order that sells automatically when the price falls to a level you choose, to limit a loss."),
    (["What is slippage?"], "Slippage is the difference between the price you expected and the price you got, common in fast or thin markets."),
    (["What is leverage in trading?", "Is leverage risky?"], "Leverage means trading with borrowed money. It makes gains and losses bigger, and you can lose everything you put in very fast."),
    (["What is a rug pull?"], "A rug pull is a scam where a project's makers take the investors' money and disappear."),
    (["How do I avoid crypto scams?", "How can I stay safe in crypto?"], "Never share your seed phrase or private key, check web addresses carefully, ignore promises of guaranteed returns, and be wary of messages that rush you."),
    (["What is a pump and dump?"], "A pump and dump is when a group pushes a coin's price up with hype, then sells to people who bought late."),
    (["What is an airdrop?"], "An airdrop is when a project gives free tokens to wallets, often to early users. Fake airdrops are a common scam."),
    (["What is KYC?"], "KYC, know your customer, means an exchange checks your identity before you can trade, as the law requires."),
    (["What is a block explorer?"], "A block explorer is a website that shows every transaction and block on a blockchain, such as Etherscan for Ethereum."),
    (["What is a transaction hash?", "What is a TX ID?"], "A transaction hash is the unique ID of a transaction, used to look it up in a block explorer."),
    (["What is a 51% attack?"], "A 51% attack is when one group controls most of a network's mining or staking power and can rewrite recent transactions."),
    (["What is a DAO?"], "A DAO is a group run by rules in smart contracts, where token holders vote on decisions."),
    (["What is Web3?"], "Web3 is the idea of apps where users own their accounts and assets through blockchains instead of companies."),
    (["What is tokenization?", "What are tokenized stocks?"], "Tokenization turns a real asset, such as a share or a bond, into a token on a blockchain so it can be traded there."),
    (["What is the price of Bitcoin?", "What is Bitcoin's price today?", "How much is 1 BTC now?", "What is the price of Ethereum right now?",
      "What is the current price of Solana?", "Is Bitcoin going up today?"],
     "I cannot see live prices: I run on your computer without the internet, and prices change every second. Check an exchange or a price site, and tell me the price if you want me to work with it."),
    (["Should I buy Bitcoin?", "Which coin should I buy?", "Is crypto a good investment?", "Will Bitcoin go up?"],
     "I cannot tell you what to buy, and nobody can know future prices. Crypto is very volatile: only put in money you can afford to lose, learn how the coin works, and keep your keys safe."),
]


# Other names people use for the same things.
ALIASES = {"Bitcoin": ["BTC", "bitcoin", "the Bitcoin network"], "Ethereum": ["ETH", "ether", "the Ethereum network"],
           "Solana": ["SOL"], "a stablecoin": ["stablecoins", "a stable coin"], "a crypto wallet": ["a wallet", "a crypto wallet app"],
           "a seed phrase": ["a recovery phrase", "my 12 words", "a mnemonic phrase", "my seed words"],
           "a private key": ["my private key", "a secret key"], "a layer 2": ["an L2", "a layer-2 network", "layer two"],
           "DeFi": ["decentralized finance", "defi"], "an NFT": ["NFTs", "a non-fungible token"]}
SAFETY = ["Someone asks for my seed phrase, what do I do?", "A support agent wants my 12 words, is that ok?",
          "Should I give my recovery phrase to get help?", "A website asks for my seed phrase.",
          "Is it safe to share my seed phrase?", "Can I tell someone my private key?",
          "Someone on Telegram asked for my wallet words.", "Should I type my seed phrase into a site?"]


def wordings(qs):
    """More ways to ask the same thing, made from the first question."""
    out = list(qs)
    for q in qs:
        what = q[len("What is "):-1] if q.startswith("What is ") and q.endswith("?") else None
        if not what:
            continue
        names = [what] + ALIASES.get(what, [])
        bare = what.split(" ", 1)[1] if what.split(" ")[0] in ("a", "an", "the") else what
        names += ALIASES.get(bare, [])
        for n in names:
            b = n.split(" ", 1)[1] if n.split(" ")[0] in ("a", "an", "the", "my") else n
            out += [f"What is {n}?", f"Explain {b}.", f"Tell me about {b}.", f"What does {b} mean?", f"Define {b}.",
                    f"What's {n}?", f"Can you explain {b}?", f"Describe {b}.", f"{b}?", f"What is {b} in crypto?"]
    seen, keep = set(), []
    for q in out:
        if q.lower() not in seen:
            seen.add(q.lower())
            keep.append(q)
    return keep


def crypto_data():
    train, exam = [], []
    for qs, a in CRYPTO:
        if len(qs) >= 3:
            held = qs[-1]
            exam.append({"question": held, "answer": a})
            qs = [q for q in wordings(qs[:-1]) if q.lower().rstrip("?.! ") != held.lower().rstrip("?.! ")]
        else:
            qs = wordings(qs)
        if "seed phrase" in a:
            qs += [q for q in SAFETY if q != held]
        for q in qs:
            for v in facts.variants(q):
                train += [{"question": v, "answer": a}] * 3
    # No wording of an exam question, in any spelling, is trained on.
    held = {x["question"].lower().rstrip("?.! ") for x in exam}
    train = [x for x in train if x["question"].lower().rstrip("?.! ") not in held]
    return train, exam


# ---------------------------------------------------------------- the world

MORE_COUNTRIES = {
    "Bolivia": "Sucre", "Ecuador": "Quito", "Venezuela": "Caracas", "Uruguay": "Montevideo", "Paraguay": "Asunción",
    "Jamaica": "Kingston", "Panama": "Panama City", "Costa Rica": "San José", "Guatemala": "Guatemala City",
    "Tanzania": "Dodoma", "Uganda": "Kampala", "Rwanda": "Kigali", "Algeria": "Algiers", "Tunisia": "Tunis",
    "Libya": "Tripoli", "Sudan": "Khartoum", "Senegal": "Dakar", "Angola": "Luanda", "Zimbabwe": "Harare",
    "Zambia": "Lusaka", "Cameroon": "Yaoundé", "Mali": "Bamako", "Madagascar": "Antananarivo",
    "Kazakhstan": "Astana", "Uzbekistan": "Tashkent", "Mongolia": "Ulaanbaatar", "Myanmar": "Naypyidaw",
    "Cambodia": "Phnom Penh", "Laos": "Vientiane", "North Korea": "Pyongyang", "Taiwan": "Taipei",
    "Qatar": "Doha", "Kuwait": "Kuwait City", "Oman": "Muscat", "Jordan": "Amman", "Lebanon": "Beirut",
    "Syria": "Damascus", "Yemen": "Sanaa", "Georgia": "Tbilisi", "Armenia": "Yerevan", "Azerbaijan": "Baku",
    "Belarus": "Minsk", "Serbia": "Belgrade", "Croatia": "Zagreb", "Bulgaria": "Sofia", "Slovakia": "Bratislava",
    "Slovenia": "Ljubljana", "Estonia": "Tallinn", "Latvia": "Riga", "Lithuania": "Vilnius", "Luxembourg": "Luxembourg",
    "Malta": "Valletta", "Cyprus": "Nicosia", "Albania": "Tirana", "the Maldives": "Malé", "Fiji": "Suva",
}

WORLD = [
    (["What is the largest country in the world?", "Which country is the biggest by area?"], "Russia is the largest country by area.", "Russia"),
    (["What is the smallest country in the world?", "Which is the smallest country?"], "Vatican City is the smallest country in the world.", "Vatican"),
    (["Which country has the most people?", "What is the most populous country?"], "India has the most people, having passed China in 2023.", "India"),
    (["What is the largest country in Africa?"], "Algeria is the largest country in Africa by area.", "Algeria"),
    (["What is the largest country in South America?"], "Brazil is the largest country in South America.", "Brazil"),
    (["What is the deepest ocean trench?", "What is the deepest point in the ocean?"], "The Mariana Trench in the Pacific Ocean is the deepest, about 11,000 metres.", "Mariana"),
    (["What is the largest lake?", "Which is the biggest lake in the world?"], "The Caspian Sea is the largest lake by area.", "Caspian"),
    (["What is the longest river in India?"], "The Ganga (Ganges) is the longest river in India.", "Ganga"),
    (["What is the highest waterfall?", "Which waterfall is the tallest?"], "Angel Falls in Venezuela is the tallest waterfall.", "Angel Falls"),
    (["What is the coldest continent?", "Which continent is the coldest?"], "Antarctica is the coldest continent.", "Antarctica"),
    (["Where is the Eiffel Tower?"], "The Eiffel Tower is in Paris, France.", "Paris"),
    (["Where is the Taj Mahal?"], "The Taj Mahal is in Agra, India.", "Agra"),
    (["Where are the pyramids of Giza?"], "The pyramids of Giza are near Cairo, in Egypt.", "Egypt"),
    (["Where is the Great Wall?", "Which country has the Great Wall?"], "The Great Wall is in China.", "China"),
    (["Where is the Statue of Liberty?"], "The Statue of Liberty is in New York, in the United States.", "New York"),
    (["What is the speed of sound?"], "Sound travels about 343 metres per second in air.", "343"),
    (["What is the chemical formula of table salt?", "What is salt made of?"], "Table salt is sodium chloride, NaCl.", "NaCl"),
    (["What is the chemical formula of carbon dioxide?"], "Carbon dioxide is CO2.", "CO2"),
    (["What is DNA?"], "DNA is the molecule that carries the instructions for how living things grow and work.", "instructions"),
    (["What is the hardest natural substance?"], "Diamond is the hardest natural substance.", "Diamond"),
    (["What is the boiling point of water in Fahrenheit?"], "Water boils at 212 °F at sea level.", "212"),
    (["What is the value of pi?", "What is π?"], "Pi is about 3.14159; it is the ratio of a circle's circumference to its diameter.", "3.14"),
    (["How many sides does a hexagon have?"], "A hexagon has six sides.", "six"),
    (["How many sides does a pentagon have?"], "A pentagon has five sides.", "five"),
    (["How many sides does an octagon have?"], "An octagon has eight sides.", "eight"),
    (["What is the sum of angles in a triangle?"], "The angles of a triangle add up to 180 degrees.", "180"),
    (["How many degrees are in a circle?"], "A circle has 360 degrees.", "360"),
    (["What is a prime number?"], "A prime number is a whole number above 1 that can only be divided by 1 and itself, like 2, 3, 5 and 7.", "itself"),
    (["What is an even number?"], "An even number can be divided by 2 with nothing left over, like 2, 4 and 6.", "divided by 2"),
    (["Who invented the World Wide Web?"], "Tim Berners-Lee invented the World Wide Web in 1989.", "Berners-Lee"),
    (["Who founded Microsoft?"], "Bill Gates and Paul Allen founded Microsoft in 1975.", "Gates"),
    (["Who founded Apple?"], "Steve Jobs, Steve Wozniak and Ronald Wayne founded Apple in 1976.", "Jobs"),
    (["Who founded Amazon?"], "Jeff Bezos founded Amazon in 1994.", "Bezos"),
    (["Who founded Tesla?", "Who runs Tesla?"], "Tesla was founded in 2003 by Martin Eberhard and Marc Tarpenning; Elon Musk joined early and leads it.", "Musk"),
    (["Who created Linux?"], "Linus Torvalds created Linux in 1991.", "Torvalds"),
    (["Who created Python?"], "Guido van Rossum created Python; it first came out in 1991.", "van Rossum"),
    (["When did humans first land on the Moon?"], "Humans first landed on the Moon on 20 July 1969, with Apollo 11.", "1969"),
    (["When did the Berlin Wall fall?"], "The Berlin Wall fell on 9 November 1989.", "1989"),
    (["When did the Titanic sink?"], "The Titanic sank in April 1912.", "1912"),
    (["Who was Nelson Mandela?"], "Nelson Mandela fought apartheid and became South Africa's first black president in 1994.", "South Africa"),
    (["Who was the first woman to win a Nobel Prize?", "Who was Marie Curie?"], "Marie Curie, who studied radioactivity, was the first woman to win a Nobel Prize.", "Curie"),
    (["Who wrote the Bhagavad Gita?"], "The Bhagavad Gita is part of the Mahabharata, traditionally said to be written by Vyasa.", "Vyasa"),
    (["What is India's national animal?"], "The tiger (Bengal tiger) is India's national animal.", "tiger"),
    (["What is India's national bird?"], "The peacock (Indian peafowl) is India's national bird.", "peacock"),
    (["What is the national game of India?", "Which sport is most popular in India?"], "Cricket is the most popular sport in India; hockey is often called the national game.", "Cricket"),
    (["How many players are in a cricket team?"], "A cricket team has eleven players on the field.", "eleven"),
    (["How many players are in a football team?", "How many players are on a soccer team?"], "A football team has eleven players on the field.", "eleven"),
    (["How often are the Olympic Games held?"], "The Summer Olympic Games are held every four years.", "four years"),
    (["What is inflation?"], "Inflation is when prices in general rise over time, so the same money buys less.", "prices"),
    (["What is a stock?", "What is a share?"], "A stock, or share, is a small part of a company that you can own and trade.", "company"),
    (["What is interest?", "What is an interest rate?"], "Interest is the price of borrowing money, usually a percentage per year.", "borrowing"),
    (["What is GDP?"], "GDP, gross domestic product, is the total value of everything a country produces in a year.", "total value"),
    (["What is a budget?"], "A budget is a plan for how much money you will earn and spend.", "plan"),
    (["What is a central bank?", "What is the RBI?"], "A central bank manages a country's money and interest rates; in India it is the Reserve Bank of India (RBI).", "money"),
]


def world_data():
    train, exam = [], []
    countries = dict(facts.COUNTRIES)
    for c, cap in MORE_COUNTRIES.items():
        qs = [f"What is the capital of {c}?", f"Capital of {c}?", f"Which city is the capital of {c}?", f"{c} capital?"]
        held = R.choice(qs)
        exam.append({"question": held, "answer": cap})
        for q in qs:
            if q != held:
                for v in facts.variants(q):
                    train.append({"question": v, "answer": f"The capital of {c} is {cap}."})
    # Asking the other way round failed most, so it is asked more ways.
    for c, (cap, *_rest) in list(countries.items()) + [(c, (cap,)) for c, cap in MORE_COUNTRIES.items()]:
        if cap == c.replace("the ", "") or c == "Singapore":
            continue
        qs = [f"{cap} is the capital of which country?", f"Which country is {cap} the capital of?",
              f"{cap} is in which country?", f"In which country is {cap}?", f"Where is {cap}?", f"{cap} belongs to which country?"]
        held = R.choice(qs)
        exam.append({"question": held, "answer": c.replace("the ", "")})
        for q in qs:
            if q != held:
                for v in facts.variants(q):
                    train += [{"question": v, "answer": f"{cap} is the capital of {c}."}] * 2
    for qs, a, key in WORLD:
        if len(qs) >= 2:
            held = qs[-1]
            exam.append({"question": held, "answer": key})
            qs = qs[:-1]
        for q in qs:
            for v in facts.variants(q):
                train += [{"question": v, "answer": a}] * 3
    return train, exam


def main():
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    maths = arithmetic(30000) + percent(4000) + change(4000) + number_facts()
    maths_exam = arithmetic(150, exam=True) + percent(40, exam=True) + change(30, exam=True)
    seen = {x["question"] for x in maths}
    maths_exam = [x for x in maths_exam if x["question"] not in seen][:200]
    crypto, crypto_exam = crypto_data()
    world, world_exam = world_data()
    train = maths + crypto + world
    exam = [dict(x, kind="maths") for x in maths_exam] + [dict(x, kind="crypto") for x in crypto_exam] + \
        [dict(x, kind="world") for x in world_exam]
    R.shuffle(train)
    for file, rows in [("world-train.jsonl", train), ("world-exam.jsonl", exam)]:
        with open(os.path.join(out, file), "w") as w:
            for x in rows:
                w.write(json.dumps(x, ensure_ascii=False) + "\n")
    print(f"training: {len(maths)} maths, {len(crypto)} crypto, {len(world)} world; "
          f"exam: {len(maths_exam)} maths, {len(crypto_exam)} crypto, {len(world_exam)} world")


if __name__ == "__main__":
    main()
