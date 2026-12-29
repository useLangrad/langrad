# Speech and pictures

Langrad can write down speech, read a text aloud and make pictures. All of it runs on your computer. After the download it works without internet.

## Get the models

In the window: **Models**, then **Download**. Or in the terminal:

```
langrad models import --manifest fixtures/whisper-small.json      # speech to text, 970 MB
langrad models import --manifest fixtures/kokoro-82m.json         # reading aloud, 350 MB
langrad models import --manifest fixtures/sdxs-512.json           # pictures, 1.8 GB
```

## Speech

In the window, **Dictate** writes what you say into the message field, where you can correct it before you send it. **Read aloud** is below each answer.

```
langrad hear meeting.wav --times       # with the time of each part
langrad hear interview.wav --english   # in English, whatever was spoken
langrad say "Good morning"             # speaks
langrad say "नमस्ते" --out hello.wav     # saves a file
```

- The microphone is on only between **Dictate** and **Stop**, and for five minutes at most. The recording is not saved.
- Speech is understood in about 100 languages. Reading aloud works in English and Hindi.
- `hear` reads WAV everywhere; other kinds of sound files only on a Mac.

## Pictures

In the window: **Pictures**. Or in the terminal:

```
langrad draw "a red bicycle in front of a blue door" --out bicycle.png
```

- Write in English, in one or two sentences. The model reads about 50 words and leaves out the rest.
- Width and height can be 256 to 768 pixels, in steps of 64. On a Mac with an M4, 512 × 512 takes about 5 seconds and 1 GB of memory.
- It is a small model. Hands, faces in a crowd and writing in the picture often come out wrong.
- `--seed` with the same number makes the same picture again.
- Every file says inside that an AI model made it. Sexual pictures are refused.
- The window keeps pictures in `~/.langrad/pictures` until you erase them.
- The licence of this model, [OpenRAIL++](https://huggingface.co/stabilityai/stable-diffusion-xl-base-1.0/blob/main/LICENSE.md), allows commercial use but forbids harmful uses that it lists. They apply to you too.

### The large model

`flux2-klein-4b` makes better pictures, understands longer wishes and can change a picture you have. It is a download of 16 GB and needs minutes for each picture, so it is not offered in the window. If it is installed, the window uses it.

```
langrad models import --manifest fixtures/flux2-klein-4b.json
langrad draw "the same bicycle in the snow" --model flux2-klein-4b --from bicycle.png --out snow.png
```
