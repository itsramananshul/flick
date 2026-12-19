# Speech checks

The request file gives the intended action, development transcript and held-out transcript on each line. The talk file gives the development and held-out lines. The splits share intents and differ in wording. They test transfer to new mishearings of familiar commands. These are synthetic examples, not a random sample of conversations.

From the desktop directory, with the desktop environment active and PYTHONPATH=src, run the following.

```sh
python benchmarks/hearing/score.py dev --details
python benchmarks/hearing/score.py holdout
python benchmarks/hearing/audio.py > /tmp/flick-speech-samples.txt
python benchmarks/hearing/score.py audio --audio /tmp/flick-speech-samples.txt
```

The audio step uses two installed Mac voices and local Parakeet v3. It cuts 100, 200 or 300 ms from each recording and adds seeded white noise at 160 PCM units RMS. No machine input is posted. The scorer uses the real idle session rules, with a browser in front and Auto on. Each utterance starts in quiet surroundings. The output gives the number of utterances, starts, correct instant actions and mean milliseconds per line. Correct means the instant intent matches the intended action including its arguments. For a named website after “go to”, the target is its known URL. A request that needs planning gets no credit for a correct action. The timing includes scoring, so use the same corpus and machine for comparisons.

## Longer requests

Run `python benchmarks/hearing/long_score.py --details` in the same environment.
The long request file gives the intended verb followed by two transcripts.
The long talk file gives two conversations per line. Each split has 30 of each.
The output gives starts, starts with the expected verb and unchanged tail, and
conversation starts. It measures local routing before the contextual decision.
It does not establish whether a planner subsequently completed a task. After
the first blind score, use the second column of transcripts for regression
testing only.
