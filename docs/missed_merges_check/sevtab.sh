#!/usr/bin/env bash
# sevtab.sh REPDIR: the severity counts of markpass's summary TSVs, per product
R=$1
cols="n_profiles n_mixed n_error n_warning n_error_no_variable n_error_fill n_error_unknown n_error_one_mark n_error_several_marks n_warning_several_marks n_warning_against_order n_warning_up_unmarked"
for pre in n_ platforms_; do
  echo "== ${pre}"
  printf "%-10s" stem; for c in $cols; do printf " %s" "${c#n_}"; done; echo
  for s in nrt_ar_ar nrt_ar_gl cora_ar nrt_bo_bo cora_bo nrt_mo_mo nrt_mo_gl cora_mo; do
    f=$R/$s.summary.tsv; [[ -f $f ]] || continue
    printf "%-10s" $s
    for c in $cols; do
      [[ $pre == platforms_ && $c == n_profiles ]] && { printf " %s" "-"; continue; }
      [[ $pre == platforms_ && $c == n_mixed ]] && { printf " %s" "-"; continue; }
      k=${pre}${c#n_}
      awk -F'\t' -v k="$k" 'NR==1{for(i=1;i<=NF;i++) if($i==k) j=i; next} {printf " %s", (j? $j : "?")}' $f
    done; echo
  done
done
