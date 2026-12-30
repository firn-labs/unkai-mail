<script lang="ts">
  /**
   * The cloud sea: a peak above the clouds, "unkai" in one picture.
   *
   * Behind the lock screen and the setup, and in the reader while no mail
   * is open.  Fills its positioned parent and is decoration only, so it is
   * hidden from screen readers.  The colours are mixed from the brand
   * colour of the active theme; at night the sun becomes the moon.
   */
</script>

<svg viewBox="0 0 1600 1000" preserveAspectRatio="xMidYMax slice" aria-hidden="true">
  <circle cx="1222" cy="372" r="54" class="sun" />
  <path d="M-40 600L60 560L170 486L236 512L330 452L392 488L470 470L560 392L618 430L700 474L800 440L880 470L1000 452L1120 500L1200 462L1290 402L1352 436L1430 474L1530 440L1640 486V1000H-40Z" class="far" />
  <path d="M-40 666A76 76 0 0 1 96 677A96 96 0 0 1 264 649A110 110 0 0 1 465 667A77 77 0 0 1 609 636A102 102 0 0 1 787 640A72 72 0 0 1 931 650A127 127 0 0 1 1150 680A96 96 0 0 1 1332 638A99 99 0 0 1 1502 643A90 90 0 0 1 1659 645V1000H-40Z" class="mist" />
  <path d="M430 860L560 742L640 700L716 612L772 588L842 486L884 462L948 356L972 340L1004 282L1040 336L1062 344L1104 424L1150 456L1196 536L1262 574L1330 652L1420 700L1560 860Z" class="peak" />
  <path d="M1004 282L1040 336L1062 344L1104 424L1150 456L1196 536L1262 574L1330 652L1420 700L1560 860H1190L1150 742L1100 660L1108 600L1060 520L1066 470L1024 400L1030 352Z" class="peak-lit" />
  <path d="M-40 760A123 123 0 0 1 175 777A148 148 0 0 1 428 777A84 84 0 0 1 571 758A111 111 0 0 1 789 789A108 108 0 0 1 985 742A109 109 0 0 1 1194 725A99 99 0 0 1 1368 790A82 82 0 0 1 1527 781A107 107 0 0 1 1741 733V1000H-40Z" class="cloud-back" />
  <path d="M-40 520L40 486L96 508L150 560L214 580L282 664L352 700L430 790L520 860H-40Z" class="slope" />
  <path d="M96 508L150 560L214 580L282 664L352 700L430 790L520 860H300L262 770L200 716L176 640L120 590Z" class="slope-lit" />
  <path d="M-40 856A138 138 0 0 1 200 867A115 115 0 0 1 399 869A160 160 0 0 1 686 830A145 145 0 0 1 932 856A137 137 0 0 1 1166 851A131 131 0 0 1 1415 840A127 127 0 0 1 1645 819V1000H-40Z" class="cloud" />
  <path d="M-40 1010A131 131 0 0 1 216 1058A174 174 0 0 1 549 967A212 212 0 0 1 929 980A160 160 0 0 1 1222 1005A127 127 0 0 1 1473 1045A135 135 0 0 1 1731 960V1000H-40Z" class="cloud-front" />
</svg>

<style>
  svg {
    position: absolute;
    inset: 0;
    display: block;
    width: 100%;
    height: 100%;
    --b: var(--uk-brand);
  }
  .sun { fill: #f2b765; }
  .far { fill: color-mix(in oklab, var(--b) 26%, #f4f7fa); }
  .mist { fill: color-mix(in oklab, var(--b) 15%, #f4f7fa); }
  .peak { fill: color-mix(in oklab, var(--b) 84%, #ffffff); }
  .peak-lit { fill: color-mix(in oklab, var(--b) 62%, #ffffff); }
  .cloud-back { fill: color-mix(in oklab, var(--b) 10%, #f7f9fb); }
  .slope { fill: color-mix(in oklab, var(--b) 90%, #000000); }
  .slope-lit { fill: color-mix(in oklab, var(--b) 92%, #ffffff); }
  .cloud { fill: color-mix(in oklab, var(--b) 5%, #f7f9fb); }
  .cloud-front { fill: var(--uk-sheet); }

  :global([data-mode='dark']) .sun { fill: #e7ecf2; }
  :global([data-mode='dark']) .far { fill: color-mix(in oklab, var(--b) 24%, #1b2531); }
  :global([data-mode='dark']) .mist { fill: color-mix(in oklab, var(--b) 14%, #18202b); }
  :global([data-mode='dark']) .peak { fill: color-mix(in oklab, var(--b) 72%, #10151c); }
  :global([data-mode='dark']) .peak-lit { fill: color-mix(in oklab, var(--b) 92%, #10151c); }
  :global([data-mode='dark']) .cloud-back { fill: color-mix(in oklab, var(--b) 16%, #202a37); }
  :global([data-mode='dark']) .slope { fill: color-mix(in oklab, var(--b) 34%, #0d141f); }
  :global([data-mode='dark']) .slope-lit { fill: color-mix(in oklab, var(--b) 48%, #0f1722); }
  :global([data-mode='dark']) .cloud { fill: color-mix(in oklab, var(--b) 8%, #1b2430); }
</style>
