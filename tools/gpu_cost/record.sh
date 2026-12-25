#!/bin/zsh
# GPU time per pass of a fixed scene in several settings, one after the other, with Instruments'
# Metal System Trace. Agents' sandboxes can't record, so run it outside one, while nothing else
# uses the GPU. It opens no window and makes no sound.
#
#   tools/gpu_cost/record.sh <kyper binary> <output folder> [runs each, default 2] [setting...]
set -u
[[ $# -ge 2 ]] || { echo "usage: $0 <kyper binary> <output folder> [runs each] [setting...]"; exit 1 }
binary=${1:A}
here=${0:A:h}
mkdir -p $2
out=${2:A}
runs=${3:-2}

# In seed 6's big fog bank, by rocks and a megastructure: the start of a match shows no fog.
bank="KYPER_SHIP_AT=-45,155"
# With two players the clouds lie elsewhere: here, the heap fills most of both views.
split_heap="KYPER_SHIP_AT=-140,-27 KYPER_QUICKSTART_PLAYERS=2"
# SCALE 2 is 2560x1440, 3 is 4K.
typeset -A settings=(
  1440p_full        "KYPER_SCREENSHOT_SCALE=2"
  1440p_eco         "KYPER_SCREENSHOT_SCALE=2 KYPER_GRAPHICS=eco"
  1440p_full_split  "KYPER_SCREENSHOT_SCALE=2 KYPER_QUICKSTART_PLAYERS=2"
  1440p_eco_split   "KYPER_SCREENSHOT_SCALE=2 KYPER_QUICKSTART_PLAYERS=2 KYPER_GRAPHICS=eco"
  1440p_full_no_fog "KYPER_SCREENSHOT_SCALE=2 KYPER_NO_FOG=1"
  1440p_full_half   "KYPER_SCREENSHOT_SCALE=2 KYPER_RENDER_SCALE=50"
  4k_full           "KYPER_SCREENSHOT_SCALE=3"
  4k_eco            "KYPER_SCREENSHOT_SCALE=3 KYPER_GRAPHICS=eco"
  4k_full_split     "KYPER_SCREENSHOT_SCALE=3 KYPER_QUICKSTART_PLAYERS=2"
  4k_eco_split      "KYPER_SCREENSHOT_SCALE=3 KYPER_QUICKSTART_PLAYERS=2 KYPER_GRAPHICS=eco"
  4k_full_no_fog    "KYPER_SCREENSHOT_SCALE=3 KYPER_NO_FOG=1"
  4k_full_half      "KYPER_SCREENSHOT_SCALE=3 KYPER_RENDER_SCALE=50"
  1440p_full_bank         "KYPER_SCREENSHOT_SCALE=2 $bank"
  4k_full_bank            "KYPER_SCREENSHOT_SCALE=3 $bank"
  4k_full_bank_no_fog     "KYPER_SCREENSHOT_SCALE=3 $bank KYPER_NO_FOG=1"
  4k_full_bank_fight      "KYPER_SCREENSHOT_SCALE=3 $bank KYPER_HOLD=fire KYPER_GRAPPLERS=3"
  4k_eco_bank             "KYPER_SCREENSHOT_SCALE=3 $bank KYPER_GRAPHICS=eco"
  4k_full_split_heap      "KYPER_SCREENSHOT_SCALE=3 $split_heap"
  4k_full_split_heap_no_fog "KYPER_SCREENSHOT_SCALE=3 $split_heap KYPER_NO_FOG=1"
  4k_eco_split_heap       "KYPER_SCREENSHOT_SCALE=3 $split_heap KYPER_GRAPHICS=eco"
)
chosen=(${@:4})
(( $#chosen )) || chosen=(${(ko)settings})
for name in $chosen; do
  (( ${+settings[$name]} )) || { echo "no setting $name; there are: ${(ko)settings}"; exit 1 }
done

ktrace_folder=${$(getconf DARWIN_USER_TEMP_DIR)%/}
for run in {1..$runs}; do
  for name in $chosen; do
    base=$out/${name}_$run
    rm -rf $base.*(N) ${base}_shot*(N)
    # A picture 3 s into the match tells that it runs; the one at 20 s would end the client.
    env ${=settings[$name]} KYPER_SCREENSHOT=${base}_shot.png KYPER_SCREENSHOT_SECS=3,20 \
      KYPER_QUICKSTART=600 KYPER_SEED=${KYPER_SEED:-6} KYPER_NO_AI=1 KYPER_RENDER_STATS=1 \
      KYPER_AUDIO_DEVICE=BlackHole KYPER_PROFILE_DIR=$out/profile $binary > $base.log 2>&1 &
    client=$!
    for _ in {1..240}; do
      shots=(${base}_shot*(N))
      (( $#shots )) && break
      kill -0 $client 2>/dev/null || break
      sleep 0.5
    done
    if (( ! $#shots )); then
      echo "$name $run: no match, see $base.log"
      kill $client 2>/dev/null
      wait $client 2>/dev/null
      continue
    fi
    touch $out/.recording
    xcrun xctrace record --template 'Metal System Trace' --attach $client --time-limit 2s \
      --output $base.trace > $base.xctrace.log 2>&1
    kill $client 2>/dev/null
    wait $client 2>/dev/null
    xcrun xctrace export --input $base.trace --output $base.xml \
      --xpath '/trace-toc/run[@number="1"]/data/table[@schema="metal-gpu-intervals"]' >> $base.xctrace.log 2>&1
    python3 -I $here/gpu_passes.py $base.xml $client > $base.txt 2>&1
    echo "$name $run: $(head -1 $base.txt)"
    # xctrace leaves 0.2 to 3 GB of these behind each time: remove the ones from this run.
    find $ktrace_folder -maxdepth 1 -name 'instruments*.ktrace' -newer $out/.recording -user $USER -delete 2>/dev/null
    rm -rf $base.trace $base.xml
  done
done
