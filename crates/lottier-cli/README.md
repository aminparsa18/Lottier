# lottier-cli

The `lottier` command of [Lottier](https://github.com/aminparsa18/Lottier), a Lottie renderer.

```sh
lottier info anim.json                          # size, frames, features, warnings (--json)
lottier render anim.lottie -o frame.png --frame 30 --size 512x512
lottier render sticker.tgs -o out.webp          # or .apng, .gif, out-%04d.png
lottier diff a.json b.json --frames 0..60       # FLIP between two renders, or two PNGs
```

MIT licence.
