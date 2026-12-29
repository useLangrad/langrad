#!/usr/bin/env python3
"""Plain questions and real answers for Langrad's own small model, so it
answers everyday questions in words and writes code only when asked for code.

Every fact here is written by hand in the tables below; nothing is copied from
elsewhere. Each fact is asked in many wordings. The exam asks the same facts in
wordings that training never shows.

Development tool only; nothing in the product uses Python.
usage: python3 tools/tiny-facts.py OUT_FOLDER
writes facts-train.jsonl ({"question", "answer"}) and facts-exam.jsonl
({"question", "answer"}; the answer is what a right reply must contain)
"""
import json, os, random, sys

R = random.Random(29_122_026)

# country: capital, continent, currency, main language(s) or None
COUNTRIES = {
    "India": ("New Delhi", "Asia", "the Indian rupee", None),
    "Japan": ("Tokyo", "Asia", "the yen", "Japanese"),
    "China": ("Beijing", "Asia", "the yuan (renminbi)", "Mandarin Chinese"),
    "France": ("Paris", "Europe", "the euro", "French"),
    "Germany": ("Berlin", "Europe", "the euro", "German"),
    "Italy": ("Rome", "Europe", "the euro", "Italian"),
    "Spain": ("Madrid", "Europe", "the euro", "Spanish"),
    "Portugal": ("Lisbon", "Europe", "the euro", "Portuguese"),
    "the United Kingdom": ("London", "Europe", "the pound sterling", "English"),
    "Ireland": ("Dublin", "Europe", "the euro", "English and Irish"),
    "the Netherlands": ("Amsterdam", "Europe", "the euro", "Dutch"),
    "Belgium": ("Brussels", "Europe", "the euro", "Dutch, French and German"),
    "Switzerland": ("Bern", "Europe", "the Swiss franc", "German, French, Italian and Romansh"),
    "Austria": ("Vienna", "Europe", "the euro", "German"),
    "Greece": ("Athens", "Europe", "the euro", "Greek"),
    "Sweden": ("Stockholm", "Europe", "the Swedish krona", "Swedish"),
    "Norway": ("Oslo", "Europe", "the Norwegian krone", "Norwegian"),
    "Denmark": ("Copenhagen", "Europe", "the Danish krone", "Danish"),
    "Finland": ("Helsinki", "Europe", "the euro", "Finnish and Swedish"),
    "Iceland": ("Reykjavík", "Europe", "the Icelandic króna", "Icelandic"),
    "Poland": ("Warsaw", "Europe", "the złoty", "Polish"),
    "Czechia": ("Prague", "Europe", "the Czech koruna", "Czech"),
    "Hungary": ("Budapest", "Europe", "the forint", "Hungarian"),
    "Romania": ("Bucharest", "Europe", "the Romanian leu", "Romanian"),
    "Ukraine": ("Kyiv", "Europe", "the hryvnia", "Ukrainian"),
    "Russia": ("Moscow", "Europe and Asia", "the Russian ruble", "Russian"),
    "Turkey": ("Ankara", "Europe and Asia", "the Turkish lira", "Turkish"),
    "the United States": ("Washington, D.C.", "North America", "the US dollar", "English"),
    "Canada": ("Ottawa", "North America", "the Canadian dollar", "English and French"),
    "Mexico": ("Mexico City", "North America", "the Mexican peso", "Spanish"),
    "Cuba": ("Havana", "North America", "the Cuban peso", "Spanish"),
    "Brazil": ("Brasília", "South America", "the Brazilian real", "Portuguese"),
    "Argentina": ("Buenos Aires", "South America", "the Argentine peso", "Spanish"),
    "Chile": ("Santiago", "South America", "the Chilean peso", "Spanish"),
    "Peru": ("Lima", "South America", "the sol", "Spanish"),
    "Colombia": ("Bogotá", "South America", "the Colombian peso", "Spanish"),
    "Egypt": ("Cairo", "Africa", "the Egyptian pound", "Arabic"),
    "Kenya": ("Nairobi", "Africa", "the Kenyan shilling", "Swahili and English"),
    "Nigeria": ("Abuja", "Africa", "the naira", "English"),
    "Ghana": ("Accra", "Africa", "the Ghanaian cedi", "English"),
    "Ethiopia": ("Addis Ababa", "Africa", "the birr", "Amharic"),
    "Morocco": ("Rabat", "Africa", "the Moroccan dirham", "Arabic and Berber"),
    "South Africa": ("Pretoria", "Africa", "the rand", "Zulu, Xhosa, Afrikaans, English and other languages"),
    "Australia": ("Canberra", "Oceania", "the Australian dollar", "English"),
    "New Zealand": ("Wellington", "Oceania", "the New Zealand dollar", "English and Māori"),
    "South Korea": ("Seoul", "Asia", "the South Korean won", "Korean"),
    "Thailand": ("Bangkok", "Asia", "the baht", "Thai"),
    "Vietnam": ("Hanoi", "Asia", "the đồng", "Vietnamese"),
    "Indonesia": ("Jakarta", "Asia", "the Indonesian rupiah", "Indonesian"),
    "Malaysia": ("Kuala Lumpur", "Asia", "the ringgit", "Malay"),
    "Singapore": ("Singapore", "Asia", "the Singapore dollar", "English, Malay, Mandarin and Tamil"),
    "the Philippines": ("Manila", "Asia", "the Philippine peso", "Filipino and English"),
    "Pakistan": ("Islamabad", "Asia", "the Pakistani rupee", "Urdu and English"),
    "Bangladesh": ("Dhaka", "Asia", "the taka", None),
    "Nepal": ("Kathmandu", "Asia", "the Nepalese rupee", "Nepali"),
    "Bhutan": ("Thimphu", "Asia", "the ngultrum", "Dzongkha"),
    "Sri Lanka": ("Sri Jayawardenepura Kotte", "Asia", "the Sri Lankan rupee", "Sinhala and Tamil"),
    "Afghanistan": ("Kabul", "Asia", "the afghani", "Pashto and Dari"),
    "Iran": ("Tehran", "Asia", "the Iranian rial", "Persian"),
    "Iraq": ("Baghdad", "Asia", "the Iraqi dinar", "Arabic and Kurdish"),
    "Saudi Arabia": ("Riyadh", "Asia", "the Saudi riyal", "Arabic"),
    "the United Arab Emirates": ("Abu Dhabi", "Asia", "the UAE dirham", "Arabic"),
}
CITY_STATES = {"Singapore"}

PLANETS = ["Mercury", "Venus", "Earth", "Mars", "Jupiter", "Saturn", "Uranus", "Neptune"]
ORDINAL = ["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth", "eleventh", "twelfth"]

# element: symbol, atomic number
ELEMENTS = {"hydrogen": ("H", 1), "helium": ("He", 2), "lithium": ("Li", 3), "carbon": ("C", 6), "nitrogen": ("N", 7),
            "oxygen": ("O", 8), "fluorine": ("F", 9), "neon": ("Ne", 10), "sodium": ("Na", 11), "magnesium": ("Mg", 12),
            "aluminium": ("Al", 13), "silicon": ("Si", 14), "phosphorus": ("P", 15), "sulfur": ("S", 16),
            "chlorine": ("Cl", 17), "potassium": ("K", 19), "calcium": ("Ca", 20), "iron": ("Fe", 26), "copper": ("Cu", 29),
            "zinc": ("Zn", 30), "silver": ("Ag", 47), "tin": ("Sn", 50), "gold": ("Au", 79), "mercury": ("Hg", 80),
            "lead": ("Pb", 82), "uranium": ("U", 92)}

# animal: sound, legs, baby name
ANIMALS = {"dog": ("barks", 4, "puppy"), "cat": ("meows", 4, "kitten"), "cow": ("moos", 4, "calf"),
           "horse": ("neighs", 4, "foal"), "sheep": ("bleats", 4, "lamb"), "lion": ("roars", 4, "cub"),
           "duck": ("quacks", 2, "duckling"), "pig": ("oinks", 4, "piglet"), "frog": ("croaks", 4, "tadpole"),
           "owl": ("hoots", 2, "owlet"), "goat": ("bleats", 4, "kid"), "chicken": ("clucks", 2, "chick"),
           "bear": ("growls", 4, "cub"), "elephant": ("trumpets", 4, "calf"), "snake": ("hisses", 0, "snakelet")}

DAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
MONTHS = [("January", 31), ("February", "28, or 29 in a leap year"), ("March", 31), ("April", 30), ("May", 31),
          ("June", 30), ("July", 31), ("August", 31), ("September", 30), ("October", 31), ("November", 30),
          ("December", 31)]
OPPOSITES = {"hot": "cold", "big": "small", "up": "down", "day": "night", "fast": "slow", "happy": "sad",
             "open": "closed", "light": "dark", "old": "young", "wet": "dry", "early": "late", "full": "empty",
             "high": "low", "hard": "soft", "strong": "weak", "inside": "outside", "left": "right", "win": "lose",
             "rich": "poor", "begin": "end", "push": "pull", "give": "take", "true": "false", "near": "far"}
PLURALS = {"child": "children", "mouse": "mice", "man": "men", "woman": "women", "foot": "feet", "tooth": "teeth",
           "person": "people", "box": "boxes", "city": "cities", "knife": "knives", "leaf": "leaves", "goose": "geese",
           "fish": "fish", "sheep": "sheep", "bus": "buses", "baby": "babies"}
MEANINGS = {
    "a computer": "A machine that stores and works with information by following instructions.",
    "the internet": "A worldwide network that connects computers so they can share information.",
    "a program": "A list of instructions that tells a computer what to do.",
    "a bug": "In programming, a mistake in code that makes a program behave wrongly.",
    "an algorithm": "A step-by-step method for solving a problem.",
    "a variable": "In programming, a name that holds a value.",
    "a function": "In programming, a named piece of code that does one task and can be used again.",
    "gravity": "The force that pulls things towards each other, such as objects towards the Earth.",
    "photosynthesis": "The way plants use sunlight, water and carbon dioxide to make food and give off oxygen.",
    "the sun": "The star at the centre of our solar system. It gives the Earth light and heat.",
    "the moon": "The Earth's natural satellite. It goes around the Earth about once a month.",
    "a planet": "A large body that goes around a star, like the Earth around the Sun.",
    "a star": "A huge ball of hot gas that makes its own light, like the Sun.",
    "an atom": "The smallest unit of a chemical element.",
    "electricity": "A form of energy carried by moving electric charges; it powers lights and machines.",
    "rain": "Water that falls from clouds in drops.",
    "a democracy": "A system of government in which the people choose their leaders by voting.",
    "a vaccine": "A medicine that trains the body to fight a disease before you catch it.",
    "an ecosystem": "Living things and their surroundings, working together as one system.",
    "a volcano": "An opening in the Earth's surface where hot melted rock, ash and gas come out.",
    "an earthquake": "A sudden shaking of the ground caused by movement inside the Earth.",
    "oxygen": "A gas in the air that people and animals need to breathe.",
    "a mammal": "An animal that has hair or fur and feeds its young with milk, such as a dog or a human.",
    "a reptile": "A cold-blooded animal with scales, such as a snake or a lizard.",
    "AI": "Artificial intelligence: computer programs that do tasks which normally need human thinking.",
    "Rust": "A programming language that is fast and keeps memory safe without a garbage collector.",
    "Cargo": "Rust's build tool and package manager.",
    "a compiler": "A program that turns source code into a program the computer can run.",
    "Langrad": "A program that runs AI models on your own computer and trains them privately.",
}
SCIENCE = [
    (["What is the largest planet in the solar system?", "Which planet is the biggest?"], "Jupiter is the largest planet in the solar system.", "Jupiter"),
    (["What is the smallest planet in the solar system?", "Which planet is the smallest?"], "Mercury is the smallest planet in the solar system.", "Mercury"),
    (["Which planet is closest to the Sun?", "What planet is nearest the Sun?"], "Mercury is the closest planet to the Sun.", "Mercury"),
    (["Which planet is called the Red Planet?", "What is the Red Planet?"], "Mars is called the Red Planet.", "Mars"),
    (["Which planet has the biggest rings?", "Which planet is famous for its rings?"], "Saturn has the biggest and brightest rings.", "Saturn"),
    (["How many planets are in the solar system?", "How many planets go around the Sun?"], "There are eight planets in the solar system.", "eight"),
    (["What is the closest star to Earth?", "Which star is nearest to us?"], "The Sun is the closest star to Earth.", "Sun"),
    (["At what temperature does water boil?", "What is the boiling point of water?"], "Water boils at 100 °C (212 °F) at sea level.", "100"),
    (["At what temperature does water freeze?", "What is the freezing point of water?"], "Water freezes at 0 °C (32 °F).", "0 °C"),
    (["What gas do plants take in?", "Which gas do plants use from the air?"], "Plants take in carbon dioxide and give off oxygen.", "carbon dioxide"),
    (["What gas do we breathe in?", "What do humans need to breathe?"], "We breathe in oxygen.", "oxygen"),
    (["What is H2O?", "What is the chemical formula of water?"], "H2O is water: two hydrogen atoms and one oxygen atom.", "water"),
    (["How many bones are in the adult human body?", "How many bones does an adult have?"], "An adult human has 206 bones.", "206"),
    (["What is the largest organ of the human body?", "Which organ is the biggest in the body?"], "The skin is the largest organ of the human body.", "skin"),
    (["Which organ pumps blood?", "What does the heart do?"], "The heart pumps blood around the body.", "heart"),
    (["How many teeth does an adult have?", "How many adult teeth do people have?"], "An adult usually has 32 teeth.", "32"),
    (["What is the largest ocean?", "Which ocean is the biggest?"], "The Pacific Ocean is the largest ocean.", "Pacific"),
    (["How many continents are there?", "How many continents does the Earth have?"], "There are seven continents.", "seven"),
    (["What is the largest continent?", "Which continent is the biggest?"], "Asia is the largest continent.", "Asia"),
    (["What is the tallest mountain in the world?", "Which mountain is the highest?"], "Mount Everest is the tallest mountain above sea level, about 8,849 metres high.", "Everest"),
    (["What is the longest river in the world?", "Which river is the longest?"], "The Nile is usually named the longest river, with the Amazon a close second.", "Nile"),
    (["What is the largest desert?", "Which is the biggest hot desert?"], "The Sahara is the largest hot desert; Antarctica is the largest desert of all.", "Sahara"),
    (["What is the largest animal?", "What is the biggest animal on Earth?"], "The blue whale is the largest animal that has ever lived.", "blue whale"),
    (["What is the fastest land animal?", "Which animal runs the fastest?"], "The cheetah is the fastest land animal.", "cheetah"),
    (["What is the tallest animal?", "Which animal is the tallest?"], "The giraffe is the tallest animal.", "giraffe"),
    (["How fast does light travel?", "What is the speed of light?"], "Light travels about 300,000 kilometres per second.", "300,000"),
    (["How long does the Earth take to go around the Sun?", "How long is one year?"], "The Earth takes about 365 days to go around the Sun.", "365"),
    (["How long does the Earth take to spin once?", "Why do we have day and night?"], "The Earth spins once about every 24 hours, which gives us day and night.", "24"),
    (["What colour is the sky on a clear day?", "Why is the sky blue?"], "The sky looks blue because air scatters blue sunlight more than other colours.", "blue"),
    (["What are the three states of matter?", "What are the states of matter?"], "Solid, liquid and gas.", "liquid"),
    (["What do bees make?", "What food do bees produce?"], "Bees make honey.", "honey"),
    (["How many legs does a spider have?", "How many legs do spiders have?"], "A spider has eight legs.", "eight"),
    (["How many legs does an insect have?", "How many legs do insects have?"], "An insect has six legs.", "six"),
    (["What are the primary colours?", "Which colours are primary?"], "Red, yellow and blue are the traditional primary colours; for light they are red, green and blue.", "red"),
    (["What colours make green?", "How do you make green paint?"], "Mixing blue and yellow makes green.", "blue and yellow"),
    (["How many colours are in a rainbow?", "What are the colours of the rainbow?"], "Seven: red, orange, yellow, green, blue, indigo and violet.", "seven"),
]
PEOPLE = [
    (["Who wrote Romeo and Juliet?", "Who is the author of Hamlet?"], "William Shakespeare.", "Shakespeare"),
    (["Who painted the Mona Lisa?", "Who made the painting Mona Lisa?"], "Leonardo da Vinci.", "Leonardo"),
    (["Who discovered gravity?", "Who described the law of gravity?"], "Isaac Newton described the law of gravity.", "Newton"),
    (["Who came up with the theory of relativity?", "Who was Albert Einstein?"], "Albert Einstein, a physicist known for the theory of relativity.", "Einstein"),
    (["Who invented the telephone?", "Who made the first telephone?"], "Alexander Graham Bell is credited with inventing the telephone in 1876.", "Bell"),
    (["Who invented the light bulb?", "Who made the electric light bulb practical?"], "Thomas Edison made the first practical light bulb, building on earlier work by others.", "Edison"),
    (["Who was the first person on the Moon?", "Who first walked on the Moon?"], "Neil Armstrong, in 1969.", "Armstrong"),
    (["Who was Mahatma Gandhi?", "Who led India's peaceful freedom movement?"], "Mahatma Gandhi led India's non-violent movement for independence from British rule.", "Gandhi"),
    (["Who was the first prime minister of India?", "Who was India's first prime minister?"], "Jawaharlal Nehru.", "Nehru"),
    (["When did India become independent?", "When is India's Independence Day?"], "India became independent on 15 August 1947.", "1947"),
    (["Who was the first president of the United States?", "Who was the first US president?"], "George Washington.", "Washington"),
    (["Who discovered penicillin?", "Who found the first antibiotic?"], "Alexander Fleming, in 1928.", "Fleming"),
    (["Who proposed evolution by natural selection?", "Who was Charles Darwin?"], "Charles Darwin.", "Darwin"),
    (["Who wrote the Ramayana?", "Who is the author of the Ramayana?"], "The sage Valmiki.", "Valmiki"),
    (["When did World War II end?", "In which year did the Second World War end?"], "World War II ended in 1945.", "1945"),
    (["When did World War I start?", "In which year did the First World War begin?"], "World War I began in 1914.", "1914"),
    (["Who created Rust?", "Who started the Rust language?"], "Graydon Hoare started Rust; Mozilla then supported it, and today the Rust Foundation does.", "Graydon"),
]
HOW = [
    (["How do I make tea?", "How to make a cup of tea?"], "Boil water, pour it over a tea bag or tea leaves, wait three to five minutes, then add milk or sugar if you like."),
    (["How can I sleep better?", "Tips for better sleep?"], "Go to bed at the same time each day, keep screens away before bed, avoid caffeine late in the day, and keep your room dark and cool."),
    (["How do I learn programming?", "How should I start coding?"], "Pick one language, write small programs every day, read other people's code, and build a small project you care about."),
    (["How do I stay healthy?", "How can I be healthy?"], "Eat plenty of vegetables and fruit, drink water, move every day, sleep well and see a doctor when something feels wrong."),
    (["How do I save money?", "Tips to save money?"], "Write down what you spend, set a budget, save a fixed amount each month first, and avoid buying things you do not need."),
    (["How do I focus while studying?", "How can I concentrate better?"], "Put your phone away, work in short blocks with breaks, set one clear goal for each block, and keep your desk tidy."),
    (["How do plants grow?", "What do plants need to grow?"], "Plants need sunlight, water, air and nutrients from the soil; they use sunlight to make their own food."),
    (["Why do we need water?", "Why is drinking water important?"], "Water keeps the body at the right temperature, carries nutrients, and helps every organ work."),
]
CHAT = [
    (["Hi", "Hello", "Hey", "hi there", "hello!"], ["Hello! How can I help you?", "Hi! What would you like to know?"]),
    (["Good morning", "good morning!"], ["Good morning! How can I help?"]),
    (["Good night", "gn"], ["Good night! Sleep well."]),
    (["How are you?", "how are you doing?", "How's it going?"], ["I am doing well, thank you! How can I help you?"]),
    (["Who are you?", "What are you?", "Introduce yourself"], ["I am Langrad Tiny, a very small AI model made by Langrad. I answer simple questions and write short Rust code."]),
    (["What is your name?", "what's your name?"], ["My name is Langrad Tiny."]),
    (["Who made you?", "Who created you?", "Who trained you?"], ["Langrad made me. I was trained from nothing with Langrad's own trainer."]),
    (["What can you do?", "How can you help me?"], ["I can answer simple questions about the world, do small sums, and write or fix short Rust functions."]),
    (["Thanks", "Thank you", "thank you so much", "thx"], ["You are welcome!", "Happy to help!"]),
    (["Bye", "Goodbye", "see you"], ["Goodbye! Have a nice day."]),
    (["Tell me a joke", "Say something funny", "joke please"], ["Why do programmers like dark mode? Because light attracts bugs.",
                                                                 "Why did the computer go to the doctor? It had a virus."]),
    (["Are you a robot?", "Are you human?"], ["I am an AI model, not a human. I run on your own computer."]),
    (["Do you need the internet?", "Do you work offline?"], ["No. I run fully on your computer, without the internet."]),
    (["What time is it?", "What is today's date?"], ["I cannot see a clock, so please check your computer's clock."]),
]


def variants(q):
    """A few natural spellings of one question."""
    out = {q, q.lower(), q.rstrip("?.!")}
    if q.endswith("?"):
        out.add(q.lower().rstrip("?"))
    return sorted(out)


def facts():
    """(question wordings, answer, what a right answer contains)"""
    f = []
    for c, (capital, cont, money, lang) in COUNTRIES.items():
        f.append(([f"What is the capital of {c}?", f"Capital of {c}?", f"Which city is the capital of {c}?",
                   f"What's the capital city of {c}?", f"Tell me the capital of {c}.", f"{c} capital?",
                   f"Name the capital of {c}."], f"The capital of {c} is {capital}.", capital))
        if c not in CITY_STATES:
            f.append(([f"{capital} is the capital of which country?", f"Which country has {capital} as its capital?",
                       f"Where is {capital}?"], f"{capital} is the capital of {c}.", c.replace("the ", "")))
        f.append(([f"What is the currency of {c}?", f"What money is used in {c}?", f"Which currency does {c} use?",
                   f"Currency of {c}?"], f"{c[0].upper() + c[1:]} uses {money}.", money.replace("the ", "").split(" (")[0]))
        if lang:
            f.append(([f"What language is spoken in {c}?", f"What language do people speak in {c}?",
                       f"Main language of {c}?"], f"In {c}, people mainly speak {lang}.", lang.split(",")[0].split(" and ")[0]))
        f.append(([f"Which continent is {c} in?", f"Where is {c} located?", f"{c} is in which continent?"],
                  f"{c[0].upper() + c[1:]} is in {cont}.", cont.split(" and ")[0]))
    for i, p in enumerate(PLANETS):
        f.append(([f"Which is the {ORDINAL[i]} planet from the Sun?", f"What is the {ORDINAL[i]} planet?"],
                  f"{p} is the {ORDINAL[i]} planet from the Sun.", p))
        f.append(([f"What number planet is {p}?", f"Where is {p} in the solar system?"],
                  f"{p} is the {ORDINAL[i]} planet from the Sun.", ORDINAL[i]))
    for e, (sym, num) in ELEMENTS.items():
        f.append(([f"What is the chemical symbol for {e}?", f"Symbol of {e}?", f"What is {e}'s symbol?"],
                  f"The chemical symbol for {e} is {sym}.", sym))
        f.append(([f"Which element has the symbol {sym}?", f"What element is {sym}?"],
                  f"{sym} is the symbol for {e}.", e))
        f.append(([f"What is the atomic number of {e}?", f"Atomic number of {e}?"],
                  f"The atomic number of {e} is {num}.", str(num)))
    for a, (sound, legs, baby) in ANIMALS.items():
        one = ("an " if a[0] in "aeiou" else "a ") + a
        f.append(([f"What sound does {one} make?", f"What does {one} say?"], f"{one[0].upper() + one[1:]} {sound}.", sound))
        f.append(([f"How many legs does {one} have?", f"How many legs has {one}?"],
                  f"{one[0].upper() + one[1:]} has {legs} legs." if legs else f"{one[0].upper() + one[1:]} has no legs.", str(legs) if legs else "no legs"))
        f.append(([f"What is a baby {a} called?", f"What do you call a young {a}?"], f"A baby {a} is called {"an" if baby[0] in "aeiou" else "a"} {baby}.", baby))
    for i, d in enumerate(DAYS):
        f.append(([f"What day comes after {d}?", f"Which day is after {d}?", f"What comes after {d}?"],
                  f"{DAYS[(i + 1) % 7]} comes after {d}.", DAYS[(i + 1) % 7]))
        f.append(([f"What day comes before {d}?", f"Which day is before {d}?"],
                  f"{DAYS[i - 1]} comes before {d}.", DAYS[i - 1]))
    for i, (m, n) in enumerate(MONTHS):
        f.append(([f"What month comes after {m}?", f"Which month is after {m}?"],
                  f"{MONTHS[(i + 1) % 12][0]} comes after {m}.", MONTHS[(i + 1) % 12][0]))
        f.append(([f"How many days are in {m}?", f"How many days does {m} have?"], f"{m} has {n} days.", str(n).split(",")[0]))
        f.append(([f"What number month is {m}?", f"Which month of the year is {m}?"],
                  f"{m} is the {ORDINAL[i]} month of the year.", ORDINAL[i]))
    for w, o in OPPOSITES.items():
        f.append(([f"What is the opposite of {w}?", f"Opposite of {w}?", f"What is the antonym of {w}?"],
                  f"The opposite of {w} is {o}.", o))
    for w, p in PLURALS.items():
        f.append(([f"What is the plural of {w}?", f"Plural of {w}?"], f"The plural of {w} is {p}.", p))
    for w, m in MEANINGS.items():
        bare = w.split(" ", 1)[1] if w.split(" ")[0] in ("a", "an", "the") else w
        f.append(([f"What is {w}?", f"What does {bare} mean?", f"Explain {bare}.", f"Define {bare}."], m, m.split()[1]))
    for qs, a, key in SCIENCE + PEOPLE:
        f.append((qs, a, key))
    for qs, a in HOW:
        f.append((qs, a, a.split()[0]))
    f.append((["How many days are in a week?", "How many days does a week have?"], "A week has seven days.", "seven"))
    f.append((["How many hours are in a day?", "How many hours does a day have?"], "A day has 24 hours.", "24"))
    f.append((["How many minutes are in an hour?"], "An hour has 60 minutes.", "60"))
    f.append((["How many seconds are in a minute?"], "A minute has 60 seconds.", "60"))
    f.append((["How many months are in a year?"], "A year has twelve months.", "twelve"))
    f.append((["How many days are in a year?"], "A year has 365 days, or 366 in a leap year.", "365"))
    f.append((["How many letters are in the English alphabet?"], "The English alphabet has 26 letters.", "26"))
    f.append((["How many centimetres are in a metre?"], "A metre has 100 centimetres.", "100"))
    f.append((["How many metres are in a kilometre?"], "A kilometre has 1,000 metres.", "1,000"))
    f.append((["How many grams are in a kilogram?"], "A kilogram has 1,000 grams.", "1,000"))
    return f


def sums():
    out = []
    for _ in range(6000):
        a, b = R.randint(0, 999 if R.random() < 0.4 else 99), R.randint(0, 99)
        kind = R.random()
        if kind < 0.4:
            op, val = "+", a + b
        elif kind < 0.7:
            op, val = "-", a - b
        elif kind < 0.9:
            a, b = R.randint(0, 12), R.randint(0, 12)
            op, val = "×", a * b
        else:
            b = R.randint(1, 12)
            a = b * R.randint(0, 12)
            op, val = "÷", a // b
        word = {"+": "plus", "-": "minus", "×": "times", "÷": "divided by"}[op]
        sym = {"×": R.choice(["*", "×", "x"]), "÷": R.choice(["/", "÷"])}.get(op, op)
        sym = word if R.random() < 0.25 else sym
        q = R.choice(["What is {} {} {}?", "{} {} {} =", "{} {} {}", "Calculate {} {} {}.", "how much is {} {} {}?",
                      "What's {} {} {}?"]).format(a, sym, b)
        out.append({"question": q, "answer": f"{a} {op} {b} = {val}."})
    for _ in range(300):
        n = R.randint(2, 200)
        out.append({"question": R.choice(["Is {} even or odd?", "Is {} an even number?", "Is {} odd?"]).format(n),
                    "answer": f"{n} is {'even' if n % 2 == 0 else 'odd'}."})
    return out


def main():
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    train, exam = [], []
    for qs, a, key in facts():
        # One wording of each fact with several is kept for the exam.
        if len(qs) >= 3:
            held = R.choice(qs)
            exam.append({"question": held, "answer": key})
            qs = [q for q in qs if q != held]
        for q in qs:
            for v in variants(q):
                train.append({"question": v, "answer": a})
    for qs, answers in CHAT:
        for q in qs:
            for v in variants(q):
                for _ in range(3):
                    train.append({"question": v, "answer": R.choice(answers)})
    train += sums()
    for _ in range(40):
        a, b = R.randint(0, 99), R.randint(0, 99)
        exam.append({"question": f"What is {a} plus {b}?", "answer": str(a + b)})
    R.shuffle(train)
    R.shuffle(exam)
    for file, rows in [("facts-train.jsonl", train), ("facts-exam.jsonl", exam)]:
        with open(os.path.join(out, file), "w") as w:
            for x in rows:
                w.write(json.dumps(x, ensure_ascii=False) + "\n")
    print(f"{len(facts())} facts; {len(train)} training examples, {len(exam)} exam questions")


if __name__ == "__main__":
    main()
