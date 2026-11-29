;; Ambient: the match's bed, a deep, dark drone that never quite repeats.
;;
;;     cordial play tools/sound/ambient.scm
;;     cordial render tools/sound/ambient.scm --bars 48 --wav ambient.wav
;;     cordial render tools/sound/ambient.scm --bars 48 --stems ambient-stems
;;
;; The bed plays on `bed`, the beeps on `beeps`, so `--stems` renders them apart.
;;
;; Four layers of the bed, all around D, with no rhythm to speak of:
;;
;; - a drone on D, two octaves of supersaw under a low lowpass that breathes;
;; - a pad of four supersaw voices playing a slow chord progression, eight bars
;;   (32 s) a chord, over the drone's D. Each voice keeps to a narrow range and
;;   takes the chord tone nearest to where it is, so a change of chord moves it a
;;   step or two, as a choir would, with only a short glide; where in its range
;;   it sits drifts on its own clock, so the voicings keep changing;
;; - a haze of brown noise rung through a comb tuned to the drone, so the noise
;;   hums along with it;
;; - air: soft pink noise in each ear, through bands that wander and swell, like
;;   a ventilation system far off.
;;
;; Over it, machines report their status in something like Morse: now and then
;; one taps out a short code of dits and dahs on its own steady tone, from
;; somewhere across the stereo field, then falls quiet, and a while later another
;; answers. Each machine is a plain sine tuned to D, meant to be handed to things
;; in the game (wrecks, turrets) later.
;;
;; Everything goes through a chorus and a long, dark reverb, and the top is cut,
;; so there is little above a couple of kHz. The random patterns are seeded, so a
;; render plays the same every time, but they take a new value every cycle, so
;; the piece keeps changing for as long as it plays.

(require-builtin cordial)

;; A bar is 4 s, a step (a sixteenth of it) a quarter second: the clocks below
;; count in bars.
(bpm 60)

;;@doc
;; A random value in [0, 1) that takes a new value every `bars` bars. A `noise`
;; pattern of one step changes every step, so it is stretched to the bars' steps.
(define (every-bars seed bars)
  (retime (noise seed 1) (* 16 bars)))

;;@doc
;; A random value in [0, 1) that takes a new value every `bars` bars and glides
;; to it over `seconds`: the slow, unrhythmic movement everything here rides on.
(define (drift seed bars seconds)
  (smooth (every-bars seed bars) seconds #:curve 1))

;; Drone
;; D1 and D2, the lower a touch wider, under a lowpass that opens and closes
;; over half a minute or so.

(define drone-cutoff (emap (drift 1 6 14) 90 260))
(define drone
  (-> (add (super 'saw (note->hz 26) #:detune 0.07 #:mix 0.6 #:spread 0.6)
           (mul 0.7 (super 'saw (note->hz 38) #:detune 0.06 #:mix 0.5 #:spread 0.9)))
      (svf 'low drone-cutoff 0.9)
      (mul 0.5)))

;; Pad
;; Chords around D minor that all sit on a D in the bass: Dm9, Bbmaj7, Gm9,
;; Fmaj7, Dm9 and Cadd9, which lifts the turn back to the start.

(define progression
  (retime (bars (chord 'd 'min9) (chord 'bb 'maj7) (chord 'g 'min9)
                (chord 'f 'maj7) (chord 'd 'min9) (chord 'c 'add9))
          8))

(define pad-cutoff (emap (drift 2 4 12) 280 900))

;;@doc
;; A pad voice: the chord tone nearest to a point between `low` and
;; `low + range`, the point moving every `bars` bars, a supersaw gliding briefly
;; to it, breathing at `breath` Hz, panned to `at`.
(define (pad-voice seed low range bars breath at)
  (let* ([note (quantize (add low (mul range (every-bars seed bars)))
                         progression)]
         [pitch (smooth note 0.8 #:curve 1)]
         [level (umap (lfo 'sine breath) 0.35 1)])
    ;; A gentle detune, so the saws shimmer without beating roughly, and a
    ;; triangle under them for a rounder body.
    (-> (add (super 'saw (note->hz pitch) #:detune 0.11 #:mix 0.55 #:spread 0.8)
             (mul 0.6 (osc 'triangle (note->hz pitch))))
        (mul level)
        (pan at))))

(define pad
  (-> (add (pad-voice 11 45 5 16 0.031 -0.6)
           (pad-voice 12 51 5 24 0.023 -0.2)
           (pad-voice 13 56 5 20 0.019 0.2)
           (pad-voice 14 61 5 28 0.017 0.6))
      (svf 'low pad-cutoff 0.6)
      (svf 'low 1400)
      (mul 0.19)))

;; Haze
;; Brown noise through a comb tuned to D2, its decay drifting, so the noise rings
;; faintly at the drone's harmonics, then kept to the low mids.

(define haze
  (-> (noise 'brown)
      (comb (note->hz 38) (umap (drift 3 5 10) 0.4 2.5) #:damping 900)
      (svf 'band (emap (drift 4 3 9) 150 600) 0.8)
      (mul 0.05)))

;; Air
;; Pink noise in each ear through a band that wanders between 250 Hz and 1.2 kHz,
;; each side on its own, swelling in and out over half a minute or so.

(define (air-side seed at)
  (-> (noise 'pink)
      (svf 'band (emap (drift seed 3 10) 250 1200) 0.7)
      (mul (expt (drift (+ seed 1) 4 12) 2) 0.05)
      (pan at)))

(define air (add (air-side 5 -0.7) (air-side 7 0.7)))

;; Space

(define dry
  (-> (add drone pad haze air)
      (chorus 0.35 #:rate 0.07 #:depth 0.7)))

(define wet (reverb dry 14 #:size 0.35 #:damping 1800))

(-> (add dry (mul 0.85 wet))
    (svf 'high 28)
    (svf 'low 2500)
    (mul 0.55)
    (audio-out 'bed))

;; Beeps
;; Each machine keys its tone on a grid of steps (a quarter second each): a dit
;; is a short beep at the start of a step, a dah a long one filling most of it.
;; In some bars it sends a code of a few of them from the start of the bar, now
;; and then skipping a step as a gap between letters; in the rest it is quiet.
;; Whether a bar has a code, how long it is, which steps are dits, dahs or gaps,
;; and where the machine sits in the field are seeded random patterns.

;; How long a dit and a dah key the tone, as shares of a step: 75 ms and 200 ms.
(define dit 0.3)
(define dah 0.8)

;;@doc
;; 1 on each of the first `count` steps of a bar, 0 on the rest. `count` is read
;; per step, so a pattern that changes per bar sets a new length each bar.
(define (first-steps count)
  (lt (steps 16 (lambda (i) i)) count))

;;@doc
;; A machine on note `pitch`: in a share `often` of the bars, a code of between
;; 2 and `longest` steps, each a dit or a dah, a few of them gaps.
(define (machine seed pitch often longest)
  (let* ([sending (gt (every-bars seed 1) (- 1 often))]
         [code-length (add 2 (mul (- longest 1.5) (every-bars (+ seed 1) 1)))]
         [keyed (gt (noise (+ seed 2) 16) 0.15)]
         [long (gt (noise (+ seed 3) 16) 0.55)]
         [key (gate (mul sending (first-steps code-length) keyed)
                    (add dit (mul (- dah dit) long)))])
    (-> (osc 'sine (note->hz pitch))
        (mul (adsr key 0.003 0 1 0.012))
        (pan (umap (every-bars (+ seed 4) 1) -0.8 0.8)))))

;;@doc
;; Two machines, a fifth apart: a beacon on D6 and a relay on A5.
(define beacon (mul 0.45 (machine 40 86 0.25 6)))
(define relay (mul 0.4 (machine 50 81 0.2 5)))

(define beeps (add beacon relay))

(-> (add beeps (mul 0.4 (reverb beeps 2.5 #:size 0.12 #:damping 3000)))
    (mul 0.2)
    (audio-out 'beeps))
