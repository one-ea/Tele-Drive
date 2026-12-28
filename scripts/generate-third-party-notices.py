#!/usr/bin/env python3
"""Regenerate docs/THIRD-PARTY-NOTICES.md for Tele-Drive.

Requires Python 3 (standard library only) and a checkout with `cargo` on PATH,
the locked crates.io dependencies available to Cargo, and `node_modules`
installed (`npm ci`) for the frontend package metadata.

Usage:
    python scripts/generate-third-party-notices.py           # rewrite the notices file
    python scripts/generate-third-party-notices.py --check   # exit 1 if the file is stale
    python scripts/generate-third-party-notices.py --stdout  # print instead of writing

What is generated:
  * "Frontend bundled packages" - from node_modules/@tauri-apps/{api,plugin-dialog}
    package.json and license files.
  * "Rust dependencies" - from `cargo metadata --format-version 1 --locked`
    (all non-workspace packages, their SPDX license expression, repository URL,
    copyright notices extracted from each crate's bundled license files / source
    headers, and full license texts grouped by family). The Windows x64 build
    tree marking comes from `cargo tree --locked --workspace --target
    x86_64-pc-windows-msvc -e normal,build`.

What is curated in this script:
  * The native DLL sections (TDLib, OpenSSL 3.6.1, zlib 1.3.1), the external
    WinFsp section, the winfsp-rs (LGPL-3.0-only) section, the system
    prerequisite notes and the Tauri NSIS template notice.
  * The canonical license texts in LICENSE_TEXTS (transcribed from the local
    copies documented beside each entry). The GPLv3 text is read from the
    repository's own LICENSE file so both files always agree.
  * Special-case notes/overrides for crates whose published package omits a
    LICENSE file (see COPYRIGHT_OVERRIDES and CRATE_NOTES).

The output is deterministic: no timestamps or absolute local paths are written.
All output uses LF line endings and UTF-8 without a BOM.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NOTICES_PATH = ROOT / "docs" / "THIRD-PARTY-NOTICES.md"
LICENSE_PATH = ROOT / "LICENSE"

# Canonical license texts grouped by family. Each value is a verbatim copy taken
# from a local, verified source (documented in comments where defined below).
# Provenance of the transcribed texts (each verified locally before transcription):
#   mit, apache_2_0, apache_llvm, bsd_3_clause, bsd_1_clause, isc, mpl_2_0,
#   unicode_3_0, unlicense, zero_bsd, cc0_1_0, bsl_1_0:
#       transcribed from the locked crates.io package files in the Cargo registry
#       (adler2 2.0.1 LICENSE-APACHE/LICENSE-0BSD, linux-raw-sys 0.12.1
#       LICENSE-Apache-2.0_WITH_LLVM-exception, brotli-decompressor 5.0.3 LICENSE,
#       fiat-crypto 0.2.9 LICENSE-BSD-1, libloading 0.9.1 LICENSE,
#       cssparser 0.36.0 LICENSE, unicode-ident 1.0.27 LICENSE-UNICODE,
#       winapi-util 0.1.11 UNLICENSE, dunce 1.0.5 LICENSE, ryu 1.0.23 LICENSE-BOOST)
#       and from node_modules/@tauri-apps/api/LICENSE_MIT for the MIT template.
#   zlib_body: standard zlib License wording (identical to the previously shipped block).
#   mit_0: standard SPDX MIT-0 text (no crate in the graph bundles a copy).
#   lgpl_3_0: official GNU LGPL v3.0 text (7,651 bytes), verified against the local
#       copy in the ventoy license bundle and libunistring LICENSE.LIB (whitespace /
#       fsf.org URL differences only). LGPLv3 incorporates GPLv3, which is read from
#       the repository LICENSE file at generation time.
#   lgpl_2_1: official GNU LGPL v2.1 text from Git for Windows' license bundle
#       (libiconv/COPYING.LIB), included because r-efi offers LGPL-2.1-or-later.
LICENSE_TEXTS = {
    'mit': r'''MIT License

Copyright (c) <copyright holders>

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.''',
    'apache_2_0': r'''                              Apache License
                        Version 2.0, January 2004
                     https://www.apache.org/licenses/LICENSE-2.0

TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION

1. Definitions.

   "License" shall mean the terms and conditions for use, reproduction,
   and distribution as defined by Sections 1 through 9 of this document.

   "Licensor" shall mean the copyright owner or entity authorized by
   the copyright owner that is granting the License.

   "Legal Entity" shall mean the union of the acting entity and all
   other entities that control, are controlled by, or are under common
   control with that entity. For the purposes of this definition,
   "control" means (i) the power, direct or indirect, to cause the
   direction or management of such entity, whether by contract or
   otherwise, or (ii) ownership of fifty percent (50%) or more of the
   outstanding shares, or (iii) beneficial ownership of such entity.

   "You" (or "Your") shall mean an individual or Legal Entity
   exercising permissions granted by this License.

   "Source" form shall mean the preferred form for making modifications,
   including but not limited to software source code, documentation
   source, and configuration files.

   "Object" form shall mean any form resulting from mechanical
   transformation or translation of a Source form, including but
   not limited to compiled object code, generated documentation,
   and conversions to other media types.

   "Work" shall mean the work of authorship, whether in Source or
   Object form, made available under the License, as indicated by a
   copyright notice that is included in or attached to the work
   (an example is provided in the Appendix below).

   "Derivative Works" shall mean any work, whether in Source or Object
   form, that is based on (or derived from) the Work and for which the
   editorial revisions, annotations, elaborations, or other modifications
   represent, as a whole, an original work of authorship. For the purposes
   of this License, Derivative Works shall not include works that remain
   separable from, or merely link (or bind by name) to the interfaces of,
   the Work and Derivative Works thereof.

   "Contribution" shall mean any work of authorship, including
   the original version of the Work and any modifications or additions
   to that Work or Derivative Works thereof, that is intentionally
   submitted to Licensor for inclusion in the Work by the copyright owner
   or by an individual or Legal Entity authorized to submit on behalf of
   the copyright owner. For the purposes of this definition, "submitted"
   means any form of electronic, verbal, or written communication sent
   to the Licensor or its representatives, including but not limited to
   communication on electronic mailing lists, source code control systems,
   and issue tracking systems that are managed by, or on behalf of, the
   Licensor for the purpose of discussing and improving the Work, but
   excluding communication that is conspicuously marked or otherwise
   designated in writing by the copyright owner as "Not a Contribution."

   "Contributor" shall mean Licensor and any individual or Legal Entity
   on behalf of whom a Contribution has been received by Licensor and
   subsequently incorporated within the Work.

2. Grant of Copyright License. Subject to the terms and conditions of
   this License, each Contributor hereby grants to You a perpetual,
   worldwide, non-exclusive, no-charge, royalty-free, irrevocable
   copyright license to reproduce, prepare Derivative Works of,
   publicly display, publicly perform, sublicense, and distribute the
   Work and such Derivative Works in Source or Object form.

3. Grant of Patent License. Subject to the terms and conditions of
   this License, each Contributor hereby grants to You a perpetual,
   worldwide, non-exclusive, no-charge, royalty-free, irrevocable
   (except as stated in this section) patent license to make, have made,
   use, offer to sell, sell, import, and otherwise transfer the Work,
   where such license applies only to those patent claims licensable
   by such Contributor that are necessarily infringed by their
   Contribution(s) alone or by combination of their Contribution(s)
   with the Work to which such Contribution(s) was submitted. If You
   institute patent litigation against any entity (including a
   cross-claim or counterclaim in a lawsuit) alleging that the Work
   or a Contribution incorporated within the Work constitutes direct
   or contributory patent infringement, then any patent licenses
   granted to You under this License for that Work shall terminate
   as of the date such litigation is filed.

4. Redistribution. You may reproduce and distribute copies of the
   Work or Derivative Works thereof in any medium, with or without
   modifications, and in Source or Object form, provided that You
   meet the following conditions:

   (a) You must give any other recipients of the Work or
       Derivative Works a copy of this License; and

   (b) You must cause any modified files to carry prominent notices
       stating that You changed the files; and

   (c) You must retain, in the Source form of any Derivative Works
       that You distribute, all copyright, patent, trademark, and
       attribution notices from the Source form of the Work,
       excluding those notices that do not pertain to any part of
       the Derivative Works; and

   (d) If the Work includes a "NOTICE" text file as part of its
       distribution, then any Derivative Works that You distribute must
       include a readable copy of the attribution notices contained
       within such NOTICE file, excluding those notices that do not
       pertain to any part of the Derivative Works, in at least one
       of the following places: within a NOTICE text file distributed
       as part of the Derivative Works; within the Source form or
       documentation, if provided along with the Derivative Works; or,
       within a display generated by the Derivative Works, if and
       wherever such third-party notices normally appear. The contents
       of the NOTICE file are for informational purposes only and
       do not modify the License. You may add Your own attribution
       notices within Derivative Works that You distribute, alongside
       or as an addendum to the NOTICE text from the Work, provided
       that such additional attribution notices cannot be construed
       as modifying the License.

   You may add Your own copyright statement to Your modifications and
   may provide additional or different license terms and conditions
   for use, reproduction, or distribution of Your modifications, or
   for any such Derivative Works as a whole, provided Your use,
   reproduction, and distribution of the Work otherwise complies with
   the conditions stated in this License.

5. Submission of Contributions. Unless You explicitly state otherwise,
   any Contribution intentionally submitted for inclusion in the Work
   by You to the Licensor shall be under the terms and conditions of
   this License, without any additional terms or conditions.
   Notwithstanding the above, nothing herein shall supersede or modify
   the terms of any separate license agreement you may have executed
   with Licensor regarding such Contributions.

6. Trademarks. This License does not grant permission to use the trade
   names, trademarks, service marks, or product names of the Licensor,
   except as required for reasonable and customary use in describing the
   origin of the Work and reproducing the content of the NOTICE file.

7. Disclaimer of Warranty. Unless required by applicable law or
   agreed to in writing, Licensor provides the Work (and each
   Contributor provides its Contributions) on an "AS IS" BASIS,
   WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or
   implied, including, without limitation, any warranties or conditions
   of TITLE, NON-INFRINGEMENT, MERCHANTABILITY, or FITNESS FOR A
   PARTICULAR PURPOSE. You are solely responsible for determining the
   appropriateness of using or redistributing the Work and assume any
   risks associated with Your exercise of permissions under this License.

8. Limitation of Liability. In no event and under no legal theory,
   whether in tort (including negligence), contract, or otherwise,
   unless required by applicable law (such as deliberate and grossly
   negligent acts) or agreed to in writing, shall any Contributor be
   liable to You for damages, including any direct, indirect, special,
   incidental, or consequential damages of any character arising as a
   result of this License or out of the use or inability to use the
   Work (including but not limited to damages for loss of goodwill,
   work stoppage, computer failure or malfunction, or any and all
   other commercial damages or losses), even if such Contributor
   has been advised of the possibility of such damages.

9. Accepting Warranty or Additional Liability. While redistributing
   the Work or Derivative Works thereof, You may choose to offer,
   and charge a fee for, acceptance of support, warranty, indemnity,
   or other liability obligations and/or rights consistent with this
   License. However, in accepting such obligations, You may act only
   on Your own behalf and on Your sole responsibility, not on behalf
   of any other Contributor, and only if You agree to indemnify,
   defend, and hold each Contributor harmless for any liability
   incurred by, or claims asserted against, such Contributor by reason
   of your accepting any such warranty or additional liability.

END OF TERMS AND CONDITIONS

APPENDIX: How to apply the Apache License to your work.

   To apply the Apache License to your work, attach the following
   boilerplate notice, with the fields enclosed by brackets "[]"
   replaced with your own identifying information. (Don't include
   the brackets!)  The text should be enclosed in the appropriate
   comment syntax for the file format. We also recommend that a
   file or class name and description of purpose be included on the
   same "printed page" as the copyright notice for easier
   identification within third-party archives.

Copyright [yyyy] [name of copyright owner]

Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

	https://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software
distributed under the License is distributed on an "AS IS" BASIS,
WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
See the License for the specific language governing permissions and
limitations under the License.''',
    'llvm_exception': r'''LLVM Exceptions to the Apache 2.0 License ----

As an exception, if, as a result of your compiling your source code, portions
of this Software are embedded into an Object form of such source code, you
may redistribute such embedded portions in such Object form without complying
with the conditions of Sections 4(a), 4(b) and 4(d) of the License.

In addition, if you combine or link compiled forms of this Software with
software that is licensed under the GPLv2 ("Combined Software") and if a
court of competent jurisdiction determines that the patent provision (Section
3), the indemnity provision (Section 9) or other Section of the License
conflicts with the conditions of the GPLv2, you may retroactively and
prospectively choose to deem waived or otherwise exclude such Section(s) of
the License, but only in their entirety and only with respect to the Combined
Software.''',
    'bsd_3_clause': r'''Copyright (c) <copyright holders>
All rights reserved.

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.''',
    'bsd_1_clause': r'''The BSD 1-Clause License (BSD-1-Clause)

Copyright (c) 2015-2020 the fiat-crypto authors (see the AUTHORS file)
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

    1. Redistributions of source code must retain the above copyright
       notice, this list of conditions and the following disclaimer.

THIS SOFTWARE IS PROVIDED BY the fiat-crypto authors "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO,
THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL Berkeley Software Design,
Inc. BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL,
EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.''',
    'isc': r'''Copyright (c) <copyright holders>

Permission to use, copy, modify, and/or distribute this software for any purpose with or without
fee is hereby granted, provided that the above copyright notice and this permission notice appear
in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS
SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE
AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT,
NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF
THIS SOFTWARE.''',
    'mpl_2_0': r'''Mozilla Public License Version 2.0
==================================

1. Definitions
--------------

1.1. "Contributor"
    means each individual or legal entity that creates, contributes to
    the creation of, or owns Covered Software.

1.2. "Contributor Version"
    means the combination of the Contributions of others (if any) used
    by a Contributor and that particular Contributor's Contribution.

1.3. "Contribution"
    means Covered Software of a particular Contributor.

1.4. "Covered Software"
    means Source Code Form to which the initial Contributor has attached
    the notice in Exhibit A, the Executable Form of such Source Code
    Form, and Modifications of such Source Code Form, in each case
    including portions thereof.

1.5. "Incompatible With Secondary Licenses"
    means

    (a) that the initial Contributor has attached the notice described
        in Exhibit B to the Covered Software; or

    (b) that the Covered Software was made available under the terms of
        version 1.1 or earlier of the License, but not also under the
        terms of a Secondary License.

1.6. "Executable Form"
    means any form of the work other than Source Code Form.

1.7. "Larger Work"
    means a work that combines Covered Software with other material, in
    a separate file or files, that is not Covered Software.

1.8. "License"
    means this document.

1.9. "Licensable"
    means having the right to grant, to the maximum extent possible,
    whether at the time of the initial grant or subsequently, any and
    all of the rights conveyed by this License.

1.10. "Modifications"
    means any of the following:

    (a) any file in Source Code Form that results from an addition to,
        deletion from, or modification of the contents of Covered
        Software; or

    (b) any new file in Source Code Form that contains any Covered
        Software.

1.11. "Patent Claims" of a Contributor
    means any patent claim(s), including without limitation, method,
    process, and apparatus claims, in any patent Licensable by such
    Contributor that would be infringed, but for the grant of the
    License, by the making, using, selling, offering for sale, having
    made, import, or transfer of either its Contributions or its
    Contributor Version.

1.12. "Secondary License"
    means either the GNU General Public License, Version 2.0, the GNU
    Lesser General Public License, Version 2.1, the GNU Affero General
    Public License, Version 3.0, or any later versions of those
    licenses.

1.13. "Source Code Form"
    means the form of the work preferred for making modifications.

1.14. "You" (or "Your")
    means an individual or a legal entity exercising rights under this
    License. For legal entities, "You" includes any entity that
    controls, is controlled by, or is under common control with You. For
    purposes of this definition, "control" means (a) the power, direct
    or indirect, to cause the direction or management of such entity,
    whether by contract or otherwise, or (b) ownership of more than
    fifty percent (50%) of the outstanding shares or beneficial
    ownership of such entity.

2. License Grants and Conditions
--------------------------------

2.1. Grants

Each Contributor hereby grants You a world-wide, royalty-free,
non-exclusive license:

(a) under intellectual property rights (other than patent or trademark)
    Licensable by such Contributor to use, reproduce, make available,
    modify, display, perform, distribute, and otherwise exploit its
    Contributions, either on an unmodified basis, with Modifications, or
    as part of a Larger Work; and

(b) under Patent Claims of such Contributor to make, use, sell, offer
    for sale, have made, import, and otherwise transfer either its
    Contributions or its Contributor Version.

2.2. Effective Date

The licenses granted in Section 2.1 with respect to any Contribution
become effective for each Contribution on the date the Contributor first
distributes such Contribution.

2.3. Limitations on Grant Scope

The licenses granted in this Section 2 are the only rights granted under
this License. No additional rights or licenses will be implied from the
distribution or licensing of Covered Software under this License.
Notwithstanding Section 2.1(b) above, no patent license is granted by a
Contributor:

(a) for any code that a Contributor has removed from Covered Software;
    or

(b) for infringements caused by: (i) Your and any other third party's
    modifications of Covered Software, or (ii) the combination of its
    Contributions with other software (except as part of its Contributor
    Version); or

(c) under Patent Claims infringed by Covered Software in the absence of
    its Contributions.

This License does not grant any rights in the trademarks, service marks,
or logos of any Contributor (except as may be necessary to comply with
the notice requirements in Section 3.4).

2.4. Subsequent Licenses

No Contributor makes additional grants as a result of Your choice to
distribute the Covered Software under a subsequent version of this
License (see Section 10.2) or under the terms of a Secondary License (if
permitted under the terms of Section 3.3).

2.5. Representation

Each Contributor represents that the Contributor believes its
Contributions are its original creation(s) or it has sufficient rights
to grant the rights to its Contributions conveyed by this License.

2.6. Fair Use

This License is not intended to limit any rights You have under
applicable copyright doctrines of fair use, fair dealing, or other
equivalents.

2.7. Conditions

Sections 3.1, 3.2, 3.3, and 3.4 are conditions of the licenses granted
in Section 2.1.

3. Responsibilities
-------------------

3.1. Distribution of Source Form

All distribution of Covered Software in Source Code Form, including any
Modifications that You create or to which You contribute, must be under
the terms of this License. You must inform recipients that the Source
Code Form of the Covered Software is governed by the terms of this
License, and how they can obtain a copy of this License. You may not
attempt to alter or restrict the recipients' rights in the Source Code
Form.

3.2. Distribution of Executable Form

If You distribute Covered Software in Executable Form then:

(a) such Covered Software must also be made available in Source Code
    Form, as described in Section 3.1, and You must inform recipients of
    the Executable Form how they can obtain a copy of such Source Code
    Form by reasonable means in a timely manner, at a charge no more
    than the cost of distribution to the recipient; and

(b) You may distribute such Executable Form under the terms of this
    License, or sublicense it under different terms, provided that the
    license for the Executable Form does not attempt to limit or alter
    the recipients' rights in the Source Code Form under this License.

3.3. Distribution of a Larger Work

You may create and distribute a Larger Work under terms of Your choice,
provided that You also comply with the requirements of this License for
the Covered Software. If the Larger Work is a combination of Covered
Software with a work governed by one or more Secondary Licenses, and the
Covered Software is not Incompatible With Secondary Licenses, this
License permits You to additionally distribute such Covered Software
under the terms of such Secondary License(s), so that the recipient of
the Larger Work may, at their option, further distribute the Covered
Software under the terms of either this License or such Secondary
License(s).

3.4. Notices

You may not remove or alter the substance of any license notices
(including copyright notices, patent notices, disclaimers of warranty,
or limitations of liability) contained within the Source Code Form of
the Covered Software, except that You may alter any license notices to
the extent required to remedy known factual inaccuracies.

3.5. Application of Additional Terms

You may choose to offer, and to charge a fee for, warranty, support,
indemnity or liability obligations to one or more recipients of Covered
Software. However, You may do so only on Your own behalf, and not on
behalf of any Contributor. You must make it absolutely clear that any
such warranty, support, indemnity, or liability obligation is offered by
You alone, and You hereby agree to indemnify every Contributor for any
liability incurred by such Contributor as a result of warranty, support,
indemnity or liability terms You offer. You may include additional
disclaimers of warranty and limitations of liability specific to any
jurisdiction.

4. Inability to Comply Due to Statute or Regulation
---------------------------------------------------

If it is impossible for You to comply with any of the terms of this
License with respect to some or all of the Covered Software due to
statute, judicial order, or regulation then You must: (a) comply with
the terms of this License to the maximum extent possible; and (b)
describe the limitations and the code they affect. Such description must
be placed in a text file included with all distributions of the Covered
Software under this License. Except to the extent prohibited by statute
or regulation, such description must be sufficiently detailed for a
recipient of ordinary skill to be able to understand it.

5. Termination
--------------

5.1. The rights granted under this License will terminate automatically
if You fail to comply with any of its terms. However, if You become
compliant, then the rights granted under this License from a particular
Contributor are reinstated (a) provisionally, unless and until such
Contributor explicitly and finally terminates Your grants, and (b) on an
ongoing basis, if such Contributor fails to notify You of the
non-compliance by some reasonable means prior to 60 days after You have
come back into compliance. Moreover, Your grants from a particular
Contributor are reinstated on an ongoing basis if such Contributor
notifies You of the non-compliance by some reasonable means, this is the
first time You have received notice of non-compliance with this License
from such Contributor, and You become compliant prior to 30 days after
Your receipt of the notice.

5.2. If You initiate litigation against any entity by asserting a patent
infringement claim (excluding declaratory judgment actions,
counter-claims, and cross-claims) alleging that a Contributor Version
directly or indirectly infringes any patent, then the rights granted to
You by any and all Contributors for the Covered Software under Section
2.1 of this License shall terminate.

5.3. In the event of termination under Sections 5.1 or 5.2 above, all
end user license agreements (excluding distributors and resellers) which
have been validly granted by You or Your distributors under this License
prior to termination shall survive termination.

************************************************************************
*                                                                      *
*  6. Disclaimer of Warranty                                           *
*  -------------------------                                           *
*                                                                      *
*  Covered Software is provided under this License on an "as is"       *
*  basis, without warranty of any kind, either expressed, implied, or  *
*  statutory, including, without limitation, warranties that the       *
*  Covered Software is free of defects, merchantable, fit for a        *
*  particular purpose or non-infringing. The entire risk as to the     *
*  quality and performance of the Covered Software is with You.        *
*  Should any Covered Software prove defective in any respect, You     *
*  (not any Contributor) assume the cost of any necessary servicing,   *
*  repair, or correction. This disclaimer of warranty constitutes an   *
*  essential part of this License. No use of any Covered Software is   *
*  authorized under this License except under this disclaimer.         *
*                                                                      *
************************************************************************

************************************************************************
*                                                                      *
*  7. Limitation of Liability                                          *
*  --------------------------                                          *
*                                                                      *
*  Under no circumstances and under no legal theory, whether tort      *
*  (including negligence), contract, or otherwise, shall any           *
*  Contributor, or anyone who distributes Covered Software as          *
*  permitted above, be liable to You for any direct, indirect,         *
*  special, incidental, or consequential damages of any character      *
*  including, without limitation, damages for lost profits, loss of    *
*  goodwill, work stoppage, computer failure or malfunction, or any    *
*  and all other commercial damages or losses, even if such party      *
*  shall have been informed of the possibility of such damages. This   *
*  limitation of liability shall not apply to liability for death or   *
*  personal injury resulting from such party's negligence to the       *
*  extent applicable law prohibits such limitation. Some               *
*  jurisdictions do not allow the exclusion or limitation of           *
*  incidental or consequential damages, so this exclusion and          *
*  limitation may not apply to You.                                    *
*                                                                      *
************************************************************************

8. Litigation
-------------

Any litigation relating to this License may be brought only in the
courts of a jurisdiction where the defendant maintains its principal
place of business and such litigation shall be governed by laws of that
jurisdiction, without reference to its conflict-of-law provisions.
Nothing in this Section shall prevent a party's ability to bring
cross-claims or counter-claims.

9. Miscellaneous
----------------

This License represents the complete agreement concerning the subject
matter hereof. If any provision of this License is held to be
unenforceable, such provision shall be reformed only to the extent
necessary to make it enforceable. Any law or regulation which provides
that the language of a contract shall be construed against the drafter
shall not be used to construe this License against a Contributor.

10. Versions of the License
---------------------------

10.1. New Versions

Mozilla Foundation is the license steward. Except as provided in Section
10.3, no one other than the license steward has the right to modify or
publish new versions of this License. Each version will be given a
distinguishing version number.

10.2. Effect of New Versions

You may distribute the Covered Software under the terms of the version
of the License under which You originally received the Covered Software,
or under the terms of any subsequent version published by the license
steward.

10.3. Modified Versions

If you create software not governed by this License, and you want to
create a new license for such software, you may create and use a
modified version of this License if you rename the license and remove
any references to the name of the license steward (except to note that
such modified license differs from this License).

10.4. Distributing Source Code Form that is Incompatible With Secondary
Licenses

If You choose to distribute Source Code Form that is Incompatible With
Secondary Licenses under the terms of this version of the License, the
notice described in Exhibit B of this License must be attached.

Exhibit A - Source Code Form License Notice
-------------------------------------------

  This Source Code Form is subject to the terms of the Mozilla Public
  License, v. 2.0. If a copy of the MPL was not distributed with this
  file, You can obtain one at http://mozilla.org/MPL/2.0/.

If it is not possible or desirable to put the notice in a particular
file, then You may include the notice in a location (such as a LICENSE
file in a relevant directory) where a recipient would be likely to look
for such a notice.

You may add additional accurate notices of copyright ownership.

Exhibit B - "Incompatible With Secondary Licenses" Notice
---------------------------------------------------------

  This Source Code Form is "Incompatible With Secondary Licenses", as
  defined by the Mozilla Public License, v. 2.0.''',
    'unicode_3_0': r'''UNICODE LICENSE V3

COPYRIGHT AND PERMISSION NOTICE

Copyright © 1991-2023 Unicode, Inc.

NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.''',
    'unlicense': r'''This is free and unencumbered software released into the public domain.

Anyone is free to copy, modify, publish, use, compile, sell, or
distribute this software, either in source code form or as a compiled
binary, for any purpose, commercial or non-commercial, and by any
means.

In jurisdictions that recognize copyright laws, the author or authors
of this software dedicate any and all copyright interest in the
software to the public domain. We make this dedication for the benefit
of the public at large and to the detriment of our heirs and
successors. We intend this dedication to be an overt act of
relinquishment in perpetuity of all present and future rights to this
software under copyright law.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS BE LIABLE FOR ANY CLAIM, DAMAGES OR
OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE,
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
OTHER DEALINGS IN THE SOFTWARE.

For more information, please refer to <http://unlicense.org/>''',
    'zero_bsd': r'''Copyright (C) Jonas Schievink <jonasschievink@gmail.com>

Permission to use, copy, modify, and/or distribute this software for
any purpose with or without fee is hereby granted.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN
AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT
OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.''',
    'cc0_1_0': r'''Creative Commons Legal Code

CC0 1.0 Universal

    CREATIVE COMMONS CORPORATION IS NOT A LAW FIRM AND DOES NOT PROVIDE
    LEGAL SERVICES. DISTRIBUTION OF THIS DOCUMENT DOES NOT CREATE AN
    ATTORNEY-CLIENT RELATIONSHIP. CREATIVE COMMONS PROVIDES THIS
    INFORMATION ON AN "AS-IS" BASIS. CREATIVE COMMONS MAKES NO WARRANTIES
    REGARDING THE USE OF THIS DOCUMENT OR THE INFORMATION OR WORKS
    PROVIDED HEREUNDER, AND DISCLAIMS LIABILITY FOR DAMAGES RESULTING FROM
    THE USE OF THIS DOCUMENT OR THE INFORMATION OR WORKS PROVIDED
    HEREUNDER.

Statement of Purpose

The laws of most jurisdictions throughout the world automatically confer
exclusive Copyright and Related Rights (defined below) upon the creator
and subsequent owner(s) (each and all, an "owner") of an original work of
authorship and/or a database (each, a "Work").

Certain owners wish to permanently relinquish those rights to a Work for
the purpose of contributing to a commons of creative, cultural and
scientific works ("Commons") that the public can reliably and without fear
of later claims of infringement build upon, modify, incorporate in other
works, reuse and redistribute as freely as possible in any form whatsoever
and for any purposes, including without limitation commercial purposes.
These owners may contribute to the Commons to promote the ideal of a free
culture and the further production of creative, cultural and scientific
works, or to gain reputation or greater distribution for their Work in
part through the use and efforts of others.

For these and/or other purposes and motivations, and without any
expectation of additional consideration or compensation, the person
associating CC0 with a Work (the "Affirmer"), to the extent that he or she
is an owner of Copyright and Related Rights in the Work, voluntarily
elects to apply CC0 to the Work and publicly distribute the Work under its
terms, with knowledge of his or her Copyright and Related Rights in the
Work and the meaning and intended legal effect of CC0 on those rights.

1. Copyright and Related Rights. A Work made available under CC0 may be
protected by copyright and related or neighboring rights ("Copyright and
Related Rights"). Copyright and Related Rights include, but are not
limited to, the following:

  i. the right to reproduce, adapt, distribute, perform, display,
     communicate, and translate a Work;
 ii. moral rights retained by the original author(s) and/or performer(s);
iii. publicity and privacy rights pertaining to a person's image or
     likeness depicted in a Work;
 iv. rights protecting against unfair competition in regards to a Work,
     subject to the limitations in paragraph 4(a), below;
  v. rights protecting the extraction, dissemination, use and reuse of data
     in a Work;
 vi. database rights (such as those arising under Directive 96/9/EC of the
     European Parliament and of the Council of 11 March 1996 on the legal
     protection of databases, and under any national implementation
     thereof, including any amended or successor version of such
     directive); and
vii. other similar, equivalent or corresponding rights throughout the
     world based on applicable law or treaty, and any national
     implementations thereof.

2. Waiver. To the greatest extent permitted by, but not in contravention
of, applicable law, Affirmer hereby overtly, fully, permanently,
irrevocably and unconditionally waives, abandons, and surrenders all of
Affirmer's Copyright and Related Rights and associated claims and causes
of action, whether now known or unknown (including existing as well as
future claims and causes of action), in the Work (i) in all territories
worldwide, (ii) for the maximum duration provided by applicable law or
treaty (including future time extensions), (iii) in any current or future
medium and for any number of copies, and (iv) for any purpose whatsoever,
including without limitation commercial, advertising or promotional
purposes (the "Waiver"). Affirmer makes the Waiver for the benefit of each
member of the public at large and to the detriment of Affirmer's heirs and
successors, fully intending that such Waiver shall not be subject to
revocation, rescission, cancellation, termination, or any other legal or
equitable action to disrupt the quiet enjoyment of the Work by the public
as contemplated by Affirmer's express Statement of Purpose.

3. Public License Fallback. Should any part of the Waiver for any reason
be judged legally invalid or ineffective under applicable law, then the
Waiver shall be preserved to the maximum extent permitted taking into
account Affirmer's express Statement of Purpose. In addition, to the
extent the Waiver is so judged Affirmer hereby grants to each affected
person a royalty-free, non transferable, non sublicensable, non exclusive,
irrevocable and unconditional license to exercise Affirmer's Copyright and
Related Rights in the Work (i) in all territories worldwide, (ii) for the
maximum duration provided by applicable law or treaty (including future
time extensions), (iii) in any current or future medium and for any number
of copies, and (iv) for any purpose whatsoever, including without
limitation commercial, advertising or promotional purposes (the
"License"). The License shall be deemed effective as of the date CC0 was
applied by Affirmer to the Work. Should any part of the License for any
reason be judged legally invalid or ineffective under applicable law, such
partial invalidity or ineffectiveness shall not invalidate the remainder
of the License, and in such case Affirmer hereby affirms that he or she
will not (i) exercise any of his or her remaining Copyright and Related
Rights in the Work or (ii) assert any associated claims and causes of
action with respect to the Work, in either case contrary to Affirmer's
express Statement of Purpose.

4. Limitations and Disclaimers.

 a. No trademark or patent rights held by Affirmer are waived, abandoned,
    surrendered, licensed or otherwise affected by this document.
 b. Affirmer offers the Work as-is and makes no representations or
    warranties of any kind concerning the Work, express, implied,
    statutory or otherwise, including without limitation warranties of
    title, merchantability, fitness for a particular purpose, non
    infringement, or the absence of latent or other defects, accuracy, or
    the present or absence of errors, whether or not discoverable, all to
    the greatest extent permissible under applicable law.
 c. Affirmer disclaims responsibility for clearing rights of other persons
    that may apply to the Work or any use thereof, including without
    limitation any person's Copyright and Related Rights in the Work.
    Further, Affirmer disclaims responsibility for obtaining any necessary
    consents, permissions or other rights required for any use of the
    Work.
 d. Affirmer understands and acknowledges that Creative Commons is not a
    party to this document and has no duty or obligation with respect to
    this CC0 or use of the Work.''',
    'bsl_1_0': r'''Boost Software License - Version 1.0 - August 17th, 2003

Permission is hereby granted, free of charge, to any person or organization
obtaining a copy of the software and accompanying documentation covered by
this license (the "Software") to use, reproduce, display, distribute,
execute, and transmit the Software, and to prepare derivative works of the
Software, and to permit third-parties to whom the Software is furnished to
do so, all subject to the following:

The copyright notices in the Software and this entire statement, including
the above license grant, this restriction and the following disclaimer,
must be included in all copies of the Software, in whole or in part, and
all derivative works of the Software, unless such copies or derivative
works are solely in the form of machine-executable object code generated by
a source language processor.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE, TITLE AND NON-INFRINGEMENT. IN NO EVENT
SHALL THE COPYRIGHT HOLDERS OR ANYONE DISTRIBUTING THE SOFTWARE BE LIABLE
FOR ANY DAMAGES OR OTHER LIABILITY, WHETHER IN CONTRACT, TORT OR OTHERWISE,
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.''',
    'zlib_body': r'''This software is provided 'as-is', without any express or implied
warranty. In no event will the authors be held liable for any damages
arising from the use of this software.

Permission is granted to anyone to use this software for any purpose,
including commercial applications, and to alter it and redistribute it
freely, subject to the following restrictions:

1. The origin of this software must not be misrepresented; you must not
   claim that you wrote the original software. If you use this software
   in a product, an acknowledgment in the product documentation would be
   appreciated but is not required.
2. Altered source versions must be plainly marked as such, and must not be
   misrepresented as being the original software.
3. This notice may not be removed or altered from any source distribution.''',
    'mit_0': r'''MIT No Attribution

Copyright <YEAR> <COPYRIGHT HOLDERS>

Permission is hereby granted, free of charge, to any person obtaining a copy of this
software and associated documentation files (the "Software"), to deal in the Software
without restriction, including without limitation the rights to use, copy, modify,
merge, publish, distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED,
INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT
HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.''',
    'lgpl_3_0': r'''                   GNU LESSER GENERAL PUBLIC LICENSE
                       Version 3, 29 June 2007

 Copyright (C) 2007 Free Software Foundation, Inc. <https://fsf.org/>
 Everyone is permitted to copy and distribute verbatim copies
 of this license document, but changing it is not allowed.


  This version of the GNU Lesser General Public License incorporates
the terms and conditions of version 3 of the GNU General Public
License, supplemented by the additional permissions listed below.

  0. Additional Definitions.

  As used herein, "this License" refers to version 3 of the GNU Lesser
General Public License, and the "GNU GPL" refers to version 3 of the GNU
General Public License.

  "The Library" refers to a covered work governed by this License,
other than an Application or a Combined Work as defined below.

  An "Application" is any work that makes use of an interface provided
by the Library, but which is not otherwise based on the Library.
Defining a subclass of a class defined by the Library is deemed a mode
of using an interface provided by the Library.

  A "Combined Work" is a work produced by combining or linking an
Application with the Library.  The particular version of the Library
with which the Combined Work was made is also called the "Linked
Version".

  The "Minimal Corresponding Source" for a Combined Work means the
Corresponding Source for the Combined Work, excluding any source code
for portions of the Combined Work that, considered in isolation, are
based on the Application, and not on the Linked Version.

  The "Corresponding Application Code" for a Combined Work means the
object code and/or source code for the Application, including any data
and utility programs needed for reproducing the Combined Work from the
Application, but excluding the System Libraries of the Combined Work.

  1. Exception to Section 3 of the GNU GPL.

  You may convey a covered work under sections 3 and 4 of this License
without being bound by section 3 of the GNU GPL.

  2. Conveying Modified Versions.

  If you modify a copy of the Library, and, in your modifications, a
facility refers to a function or data to be supplied by an Application
that uses the facility (other than as an argument passed when the
facility is invoked), then you may convey a copy of the modified
version:

   a) under this License, provided that you make a good faith effort to
   ensure that, in the event an Application does not supply the
   function or data, the facility still operates, and performs
   whatever part of its purpose remains meaningful, or

   b) under the GNU GPL, with none of the additional permissions of
   this License applicable to that copy.

  3. Object Code Incorporating Material from Library Header Files.

  The object code form of an Application may incorporate material from
a header file that is part of the Library.  You may convey such object
code under terms of your choice, provided that, if the incorporated
material is not limited to numerical parameters, data structure
layouts and accessors, or small macros, inline functions and templates
(ten or fewer lines in length), you do both of the following:

   a) Give prominent notice with each copy of the object code that the
   Library is used in it and that the Library and its use are
   covered by this License.

   b) Accompany the object code with a copy of the GNU GPL and this license
   document.

  4. Combined Works.

  You may convey a Combined Work under terms of your choice that,
taken together, effectively do not restrict modification of the
portions of the Library contained in the Combined Work and reverse
engineering for debugging such modifications, if you also do each of
the following:

   a) Give prominent notice with each copy of the Combined Work that
   the Library is used in it and that the Library and its use are
   covered by this License.

   b) Accompany the Combined Work with a copy of the GNU GPL and this license
   document.

   c) For a Combined Work that displays copyright notices during
   execution, include the copyright notice for the Library among
   these notices, as well as a reference directing the user to the
   copies of the GNU GPL and this license document.

   d) Do one of the following:

       0) Convey the Minimal Corresponding Source under the terms of this
       License, and the Corresponding Application Code in a form
       suitable for, and under terms that permit, the user to
       recombine or relink the Application with a modified version of
       the Linked Version to produce a modified Combined Work, in the
       manner specified by section 6 of the GNU GPL for conveying
       Corresponding Source.

       1) Use a suitable shared library mechanism for linking with the
       Library.  A suitable mechanism is one that (a) uses at run time
       a copy of the Library already present on the user's computer
       system, and (b) will operate properly with a modified version
       of the Library that is interface-compatible with the Linked
       Version.

   e) Provide Installation Information, but only if you would otherwise
   be required to provide such information under section 6 of the
   GNU GPL, and only to the extent that such information is
   necessary to install and execute a modified version of the
   Combined Work produced by recombining or relinking the
   Application with a modified version of the Linked Version. (If
   you use option 4d0, the Installation Information must accompany
   the Minimal Corresponding Source and Corresponding Application
   Code. If you use option 4d1, you must provide the Installation
   Information in the manner specified by section 6 of the GNU GPL
   for conveying Corresponding Source.)

  5. Combined Libraries.

  You may place library facilities that are a work based on the
Library side by side in a single library together with other library
facilities that are not Applications and are not covered by this
License, and convey such a combined library under terms of your
choice, if you do both of the following:

   a) Accompany the combined library with a copy of the same work based
   on the Library, uncombined with any other library facilities,
   conveyed under the terms of this License.

   b) Give prominent notice with the combined library that part of it
   is a work based on the Library, and explaining where to find the
   accompanying uncombined form of the same work.

  6. Revised Versions of the GNU Lesser General Public License.

  The Free Software Foundation may publish revised and/or new versions
of the GNU Lesser General Public License from time to time. Such new
versions will be similar in spirit to the present version, but may
differ in detail to address new problems or concerns.

  Each version is given a distinguishing version number. If the
Library as you received it specifies that a certain numbered version
of the GNU Lesser General Public License "or any later version"
applies to it, you have the option of following the terms and
conditions either of that published version or of any later version
published by the Free Software Foundation. If the Library as you
received it does not specify a version number of the GNU Lesser
General Public License, you may choose any version of the GNU Lesser
General Public License ever published by the Free Software Foundation.

  If the Library as you received it specifies that a proxy can decide
whether future versions of the GNU Lesser General Public License shall
apply, that proxy's public statement of acceptance of any version is
permanent authorization for you to choose that version for the
Library.''',
    'lgpl_2_1': r'''                  GNU LESSER GENERAL PUBLIC LICENSE
                       Version 2.1, February 1999

 Copyright (C) 1991, 1999 Free Software Foundation, Inc.
 <https://fsf.org/>
 Everyone is permitted to copy and distribute verbatim copies
 of this license document, but changing it is not allowed.

[This is the first released version of the Lesser GPL.  It also counts
 as the successor of the GNU Library Public License, version 2, hence
 the version number 2.1.]

                            Preamble

  The licenses for most software are designed to take away your
freedom to share and change it.  By contrast, the GNU General Public
Licenses are intended to guarantee your freedom to share and change
free software--to make sure the software is free for all its users.

  This license, the Lesser General Public License, applies to some
specially designated software packages--typically libraries--of the
Free Software Foundation and other authors who decide to use it.  You
can use it too, but we suggest you first think carefully about whether
this license or the ordinary General Public License is the better
strategy to use in any particular case, based on the explanations below.

  When we speak of free software, we are referring to freedom of use,
not price.  Our General Public Licenses are designed to make sure that
you have the freedom to distribute copies of free software (and charge
for this service if you wish); that you receive source code or can get
it if you want it; that you can change the software and use pieces of
it in new free programs; and that you are informed that you can do
these things.

  To protect your rights, we need to make restrictions that forbid
distributors to deny you these rights or to ask you to surrender these
rights.  These restrictions translate to certain responsibilities for
you if you distribute copies of the library or if you modify it.

  For example, if you distribute copies of the library, whether gratis
or for a fee, you must give the recipients all the rights that we gave
you.  You must make sure that they, too, receive or can get the source
code.  If you link other code with the library, you must provide
complete object files to the recipients, so that they can relink them
with the library after making changes to the library and recompiling
it.  And you must show them these terms so they know their rights.

  We protect your rights with a two-step method: (1) we copyright the
library, and (2) we offer you this license, which gives you legal
permission to copy, distribute and/or modify the library.

  To protect each distributor, we want to make it very clear that
there is no warranty for the free library.  Also, if the library is
modified by someone else and passed on, the recipients should know
that what they have is not the original version, so that the original
author's reputation will not be affected by problems that might be
introduced by others.

  Finally, software patents pose a constant threat to the existence of
any free program.  We wish to make sure that a company cannot
effectively restrict the users of a free program by obtaining a
restrictive license from a patent holder.  Therefore, we insist that
any patent license obtained for a version of the library must be
consistent with the full freedom of use specified in this license.

  Most GNU software, including some libraries, is covered by the
ordinary GNU General Public License.  This license, the GNU Lesser
General Public License, applies to certain designated libraries, and
is quite different from the ordinary General Public License.  We use
this license for certain libraries in order to permit linking those
libraries into non-free programs.

  When a program is linked with a library, whether statically or using
a shared library, the combination of the two is legally speaking a
combined work, a derivative of the original library.  The ordinary
General Public License therefore permits such linking only if the
entire combination fits its criteria of freedom.  The Lesser General
Public License permits more lax criteria for linking other code with
the library.

  We call this license the "Lesser" General Public License because it
does Less to protect the user's freedom than the ordinary General
Public License.  It also provides other free software developers Less
of an advantage over competing non-free programs.  These disadvantages
are the reason we use the ordinary General Public License for many
libraries.  However, the Lesser license provides advantages in certain
special circumstances.

  For example, on rare occasions, there may be a special need to
encourage the widest possible use of a certain library, so that it becomes
a de-facto standard.  To achieve this, non-free programs must be
allowed to use the library.  A more frequent case is that a free
library does the same job as widely used non-free libraries.  In this
case, there is little to gain by limiting the free library to free
software only, so we use the Lesser General Public License.

  In other cases, permission to use a particular library in non-free
programs enables a greater number of people to use a large body of
free software.  For example, permission to use the GNU C Library in
non-free programs enables many more people to use the whole GNU
operating system, as well as its variant, the GNU/Linux operating
system.

  Although the Lesser General Public License is Less protective of the
users' freedom, it does ensure that the user of a program that is
linked with the Library has the freedom and the wherewithal to run
that program using a modified version of the Library.

  The precise terms and conditions for copying, distribution and
modification follow.  Pay close attention to the difference between a
"work based on the library" and a "work that uses the library".  The
former contains code derived from the library, whereas the latter must
be combined with the library in order to run.

                  GNU LESSER GENERAL PUBLIC LICENSE
   TERMS AND CONDITIONS FOR COPYING, DISTRIBUTION AND MODIFICATION

  0. This License Agreement applies to any software library or other
program which contains a notice placed by the copyright holder or
other authorized party saying it may be distributed under the terms of
this Lesser General Public License (also called "this License").
Each licensee is addressed as "you".

  A "library" means a collection of software functions and/or data
prepared so as to be conveniently linked with application programs
(which use some of those functions and data) to form executables.

  The "Library", below, refers to any such software library or work
which has been distributed under these terms.  A "work based on the
Library" means either the Library or any derivative work under
copyright law: that is to say, a work containing the Library or a
portion of it, either verbatim or with modifications and/or translated
straightforwardly into another language.  (Hereinafter, translation is
included without limitation in the term "modification".)

  "Source code" for a work means the preferred form of the work for
making modifications to it.  For a library, complete source code means
all the source code for all modules it contains, plus any associated
interface definition files, plus the scripts used to control compilation
and installation of the library.

  Activities other than copying, distribution and modification are not
covered by this License; they are outside its scope.  The act of
running a program using the Library is not restricted, and output from
such a program is covered only if its contents constitute a work based
on the Library (independent of the use of the Library in a tool for
writing it).  Whether that is true depends on what the Library does
and what the program that uses the Library does.

  1. You may copy and distribute verbatim copies of the Library's
complete source code as you receive it, in any medium, provided that
you conspicuously and appropriately publish on each copy an
appropriate copyright notice and disclaimer of warranty; keep intact
all the notices that refer to this License and to the absence of any
warranty; and distribute a copy of this License along with the
Library.

  You may charge a fee for the physical act of transferring a copy,
and you may at your option offer warranty protection in exchange for a
fee.

  2. You may modify your copy or copies of the Library or any portion
of it, thus forming a work based on the Library, and copy and
distribute such modifications or work under the terms of Section 1
above, provided that you also meet all of these conditions:

    a) The modified work must itself be a software library.

    b) You must cause the files modified to carry prominent notices
    stating that you changed the files and the date of any change.

    c) You must cause the whole of the work to be licensed at no
    charge to all third parties under the terms of this License.

    d) If a facility in the modified Library refers to a function or a
    table of data to be supplied by an application program that uses
    the facility, other than as an argument passed when the facility
    is invoked, then you must make a good faith effort to ensure that,
    in the event an application does not supply such function or
    table, the facility still operates, and performs whatever part of
    its purpose remains meaningful.

    (For example, a function in a library to compute square roots has
    a purpose that is entirely well-defined independent of the
    application.  Therefore, Subsection 2d requires that any
    application-supplied function or table used by this function must
    be optional: if the application does not supply it, the square
    root function must still compute square roots.)

These requirements apply to the modified work as a whole.  If
identifiable sections of that work are not derived from the Library,
and can be reasonably considered independent and separate works in
themselves, then this License, and its terms, do not apply to those
sections when you distribute them as separate works.  But when you
distribute the same sections as part of a whole which is a work based
on the Library, the distribution of the whole must be on the terms of
this License, whose permissions for other licensees extend to the
entire whole, and thus to each and every part regardless of who wrote
it.

Thus, it is not the intent of this section to claim rights or contest
your rights to work written entirely by you; rather, the intent is to
exercise the right to control the distribution of derivative or
collective works based on the Library.

In addition, mere aggregation of another work not based on the Library
with the Library (or with a work based on the Library) on a volume of
a storage or distribution medium does not bring the other work under
the scope of this License.

  3. You may opt to apply the terms of the ordinary GNU General Public
License instead of this License to a given copy of the Library.  To do
this, you must alter all the notices that refer to this License, so
that they refer to the ordinary GNU General Public License, version 2,
instead of to this License.  (If a newer version than version 2 of the
ordinary GNU General Public License has appeared, then you can specify
that version instead if you wish.)  Do not make any other change in
these notices.

  Once this change is made in a given copy, it is irreversible for
that copy, so the ordinary GNU General Public License applies to all
subsequent copies and derivative works made from that copy.

  This option is useful when you wish to copy part of the code of
the Library into a program that is not a library.

  4. You may copy and distribute the Library (or a portion or
derivative of it, under Section 2) in object code or executable form
under the terms of Sections 1 and 2 above provided that you accompany
it with the complete corresponding machine-readable source code, which
must be distributed under the terms of Sections 1 and 2 above on a
medium customarily used for software interchange.

  If distribution of object code is made by offering access to copy
from a designated place, then offering equivalent access to copy the
source code from the same place satisfies the requirement to
distribute the source code, even though third parties are not
compelled to copy the source along with the object code.

  5. A program that contains no derivative of any portion of the
Library, but is designed to work with the Library by being compiled or
linked with it, is called a "work that uses the Library".  Such a
work, in isolation, is not a derivative work of the Library, and
therefore falls outside the scope of this License.

  However, linking a "work that uses the Library" with the Library
creates an executable that is a derivative of the Library (because it
contains portions of the Library), rather than a "work that uses the
library".  The executable is therefore covered by this License.
Section 6 states terms for distribution of such executables.

  When a "work that uses the Library" uses material from a header file
that is part of the Library, the object code for the work may be a
derivative work of the Library even though the source code is not.
Whether this is true is especially significant if the work can be
linked without the Library, or if the work is itself a library.  The
threshold for this to be true is not precisely defined by law.

  If such an object file uses only numerical parameters, data
structure layouts and accessors, and small macros and small inline
functions (ten lines or less in length), then the use of the object
file is unrestricted, regardless of whether it is legally a derivative
work.  (Executables containing this object code plus portions of the
Library will still fall under Section 6.)

  Otherwise, if the work is a derivative of the Library, you may
distribute the object code for the work under the terms of Section 6.
Any executables containing that work also fall under Section 6,
whether or not they are linked directly with the Library itself.

  6. As an exception to the Sections above, you may also combine or
link a "work that uses the Library" with the Library to produce a
work containing portions of the Library, and distribute that work
under terms of your choice, provided that the terms permit
modification of the work for the customer's own use and reverse
engineering for debugging such modifications.

  You must give prominent notice with each copy of the work that the
Library is used in it and that the Library and its use are covered by
this License.  You must supply a copy of this License.  If the work
during execution displays copyright notices, you must include the
copyright notice for the Library among them, as well as a reference
directing the user to the copy of this License.  Also, you must do one
of these things:

    a) Accompany the work with the complete corresponding
    machine-readable source code for the Library including whatever
    changes were used in the work (which must be distributed under
    Sections 1 and 2 above); and, if the work is an executable linked
    with the Library, with the complete machine-readable "work that
    uses the Library", as object code and/or source code, so that the
    user can modify the Library and then relink to produce a modified
    executable containing the modified Library.  (It is understood
    that the user who changes the contents of definitions files in the
    Library will not necessarily be able to recompile the application
    to use the modified definitions.)

    b) Use a suitable shared library mechanism for linking with the
    Library.  A suitable mechanism is one that (1) uses at run time a
    copy of the library already present on the user's computer system,
    rather than copying library functions into the executable, and (2)
    will operate properly with a modified version of the library, if
    the user installs one, as long as the modified version is
    interface-compatible with the version that the work was made with.

    c) Accompany the work with a written offer, valid for at
    least three years, to give the same user the materials
    specified in Subsection 6a, above, for a charge no more
    than the cost of performing this distribution.

    d) If distribution of the work is made by offering access to copy
    from a designated place, offer equivalent access to copy the above
    specified materials from the same place.

    e) Verify that the user has already received a copy of these
    materials or that you have already sent this user a copy.

  For an executable, the required form of the "work that uses the
Library" must include any data and utility programs needed for
reproducing the executable from it.  However, as a special exception,
the materials to be distributed need not include anything that is
normally distributed (in either source or binary form) with the major
components (compiler, kernel, and so on) of the operating system on
which the executable runs, unless that component itself accompanies
the executable.

  It may happen that this requirement contradicts the license
restrictions of other proprietary libraries that do not normally
accompany the operating system.  Such a contradiction means you cannot
use both them and the Library together in an executable that you
distribute.

  7. You may place library facilities that are a work based on the
Library side-by-side in a single library together with other library
facilities not covered by this License, and distribute such a combined
library, provided that the separate distribution of the work based on
the Library and of the other library facilities is otherwise
permitted, and provided that you do these two things:

    a) Accompany the combined library with a copy of the same work
    based on the Library, uncombined with any other library
    facilities.  This must be distributed under the terms of the
    Sections above.

    b) Give prominent notice with the combined library of the fact
    that part of it is a work based on the Library, and explaining
    where to find the accompanying uncombined form of the same work.

  8. You may not copy, modify, sublicense, link with, or distribute
the Library except as expressly provided under this License.  Any
attempt otherwise to copy, modify, sublicense, link with, or
distribute the Library is void, and will automatically terminate your
rights under this License.  However, parties who have received copies,
or rights, from you under this License will not have their licenses
terminated so long as such parties remain in full compliance.

  9. You are not required to accept this License, since you have not
signed it.  However, nothing else grants you permission to modify or
distribute the Library or its derivative works.  These actions are
prohibited by law if you do not accept this License.  Therefore, by
modifying or distributing the Library (or any work based on the
Library), you indicate your acceptance of this License to do so, and
all its terms and conditions for copying, distributing or modifying
the Library or works based on it.

  10. Each time you redistribute the Library (or any work based on the
Library), the recipient automatically receives a license from the
original licensor to copy, distribute, link with or modify the Library
subject to these terms and conditions.  You may not impose any further
restrictions on the recipients' exercise of the rights granted herein.
You are not responsible for enforcing compliance by third parties with
this License.

  11. If, as a consequence of a court judgment or allegation of patent
infringement or for any other reason (not limited to patent issues),
conditions are imposed on you (whether by court order, agreement or
otherwise) that contradict the conditions of this License, they do not
excuse you from the conditions of this License.  If you cannot
distribute so as to satisfy simultaneously your obligations under this
License and any other pertinent obligations, then as a consequence you
may not distribute the Library at all.  For example, if a patent
license would not permit royalty-free redistribution of the Library by
all those who receive copies directly or indirectly through you, then
the only way you could satisfy both it and this License would be to
refrain entirely from distribution of the Library.

If any portion of this section is held invalid or unenforceable under any
particular circumstance, the balance of the section is intended to apply,
and the section as a whole is intended to apply in other circumstances.

It is not the purpose of this section to induce you to infringe any
patents or other property right claims or to contest validity of any
such claims; this section has the sole purpose of protecting the
integrity of the free software distribution system which is
implemented by public license practices.  Many people have made
generous contributions to the wide range of software distributed
through that system in reliance on consistent application of that
system; it is up to the author/donor to decide if he or she is willing
to distribute software through any other system and a licensee cannot
impose that choice.

This section is intended to make thoroughly clear what is believed to
be a consequence of the rest of this License.

  12. If the distribution and/or use of the Library is restricted in
certain countries either by patents or by copyrighted interfaces, the
original copyright holder who places the Library under this License may add
an explicit geographical distribution limitation excluding those countries,
so that distribution is permitted only in or among countries not thus
excluded.  In such case, this License incorporates the limitation as if
written in the body of this License.

  13. The Free Software Foundation may publish revised and/or new
versions of the Lesser General Public License from time to time.
Such new versions will be similar in spirit to the present version,
but may differ in detail to address new problems or concerns.

Each version is given a distinguishing version number.  If the Library
specifies a version number of this License which applies to it and
"any later version", you have the option of following the terms and
conditions either of that version or of any later version published by
the Free Software Foundation.  If the Library does not specify a
license version number, you may choose any version ever published by
the Free Software Foundation.

  14. If you wish to incorporate parts of the Library into other free
programs whose distribution conditions are incompatible with these,
write to the author to ask for permission.  For software which is
copyrighted by the Free Software Foundation, write to the Free
Software Foundation; we sometimes make exceptions for this.  Our
decision will be guided by the two goals of preserving the free status
of all derivatives of our free software and of promoting the sharing
and reuse of software generally.

                            NO WARRANTY

  15. BECAUSE THE LIBRARY IS LICENSED FREE OF CHARGE, THERE IS NO
WARRANTY FOR THE LIBRARY, TO THE EXTENT PERMITTED BY APPLICABLE LAW.
EXCEPT WHEN OTHERWISE STATED IN WRITING THE COPYRIGHT HOLDERS AND/OR
OTHER PARTIES PROVIDE THE LIBRARY "AS IS" WITHOUT WARRANTY OF ANY
KIND, EITHER EXPRESSED OR IMPLIED, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
PURPOSE.  THE ENTIRE RISK AS TO THE QUALITY AND PERFORMANCE OF THE
LIBRARY IS WITH YOU.  SHOULD THE LIBRARY PROVE DEFECTIVE, YOU ASSUME
THE COST OF ALL NECESSARY SERVICING, REPAIR OR CORRECTION.

  16. IN NO EVENT UNLESS REQUIRED BY APPLICABLE LAW OR AGREED TO IN
WRITING WILL ANY COPYRIGHT HOLDER, OR ANY OTHER PARTY WHO MAY MODIFY
AND/OR REDISTRIBUTE THE LIBRARY AS PERMITTED ABOVE, BE LIABLE TO YOU
FOR DAMAGES, INCLUDING ANY GENERAL, SPECIAL, INCIDENTAL OR
CONSEQUENTIAL DAMAGES ARISING OUT OF THE USE OR INABILITY TO USE THE
LIBRARY (INCLUDING BUT NOT LIMITED TO LOSS OF DATA OR DATA BEING
RENDERED INACCURATE OR LOSSES SUSTAINED BY YOU OR THIRD PARTIES OR A
FAILURE OF THE LIBRARY TO OPERATE WITH ANY OTHER SOFTWARE), EVEN IF
SUCH HOLDER OR OTHER PARTY HAS BEEN ADVISED OF THE POSSIBILITY OF SUCH
DAMAGES.

                     END OF TERMS AND CONDITIONS

           How to Apply These Terms to Your New Libraries

  If you develop a new library, and you want it to be of the greatest
possible use to the public, we recommend making it free software that
everyone can redistribute and change.  You can do so by permitting
redistribution under these terms (or, alternatively, under the terms of the
ordinary General Public License).

  To apply these terms, attach the following notices to the library.  It is
safest to attach them to the start of each source file to most effectively
convey the exclusion of warranty; and each file should have at least the
"copyright" line and a pointer to where the full notice is found.

    <one line to give the library's name and a brief idea of what it does.>
    Copyright (C) <year>  <name of author>

    This library is free software; you can redistribute it and/or
    modify it under the terms of the GNU Lesser General Public
    License as published by the Free Software Foundation; either
    version 2.1 of the License, or (at your option) any later version.

    This library is distributed in the hope that it will be useful,
    but WITHOUT ANY WARRANTY; without even the implied warranty of
    MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
    Lesser General Public License for more details.

    You should have received a copy of the GNU Lesser General Public
    License along with this library; if not, see <https://www.gnu.org/licenses/>.

Also add information on how to contact you by electronic and paper mail.

You should also get your employer (if you work as a programmer) or your
school, if any, to sign a "copyright disclaimer" for the library, if
necessary.  Here is a sample; alter the names:

  Yoyodyne, Inc., hereby disclaims all copyright interest in the
  library `Frob' (a library for tweaking knobs) written by James Random Hacker.

  <signature of Moe Ghoul>, 1 April 1990
  Moe Ghoul, President of Vice

That's all there is to it!''',
}

# ---------------------------------------------------------------------------
# License family registry
# ---------------------------------------------------------------------------

# (key in LICENSE_TEXTS, SPDX atom, anchor id, heading title)
FAMILIES = [
    ("mit", "MIT", "license-mit", "MIT License"),
    ("apache_2_0", "Apache-2.0", "license-apache-2-0", "Apache License 2.0"),
    (
        "apache_llvm",
        "Apache-2.0 WITH LLVM-exception",
        "license-apache-2-0-with-llvm-exception",
        "Apache License 2.0 with LLVM Exception",
    ),
    ("bsd_3_clause", "BSD-3-Clause", "license-bsd-3-clause", "BSD 3-Clause License"),
    ("bsd_1_clause", "BSD-1-Clause", "license-bsd-1-clause", "BSD 1-Clause License"),
    ("isc", "ISC", "license-isc", "ISC License"),
    ("mpl_2_0", "MPL-2.0", "license-mpl-2-0", "Mozilla Public License 2.0"),
    ("unicode_3_0", "Unicode-3.0", "license-unicode-3-0", "Unicode License V3"),
    ("zlib", "Zlib", "license-zlib", "zlib License"),
    ("unlicense", "Unlicense", "license-unlicense", "The Unlicense"),
    ("zero_bsd", "0BSD", "license-0bsd", "Zero-Clause BSD (0BSD)"),
    ("cc0_1_0", "CC0-1.0", "license-cc0-1-0", "Creative Commons CC0 1.0 Universal"),
    ("mit_0", "MIT-0", "license-mit-0", "MIT No Attribution (MIT-0)"),
    ("bsl_1_0", "BSL-1.0", "license-bsl-1-0", "Boost Software License 1.0"),
    ("lgpl_3_0", "LGPL-3.0-only", "license-lgpl-3-0", "GNU Lesser General Public License v3.0"),
    ("gpl_3_0", "GPL-3.0-only", "license-gpl-3-0", "GNU General Public License v3.0"),
    ("lgpl_2_1", "LGPL-2.1-or-later", "license-lgpl-2-1-or-later", "GNU Lesser General Public License v2.1"),
]

ATOM_TO_FAMILY = {atom: (key, anchor) for key, atom, anchor, _title in FAMILIES}

# Notes attached to specific crate entries (name, version or name-only keys).
CRATE_NOTES = {
    "adler2": "`0BSD` is one of three alternatives offered alongside MIT and Apache-2.0; its text is included for completeness.",
    "alloc-stdlib": "The published crate package ships no LICENSE file or copyright header. Copyright and license are verified from the companion crate `alloc-no-stdlib` 2.0.4 and from `Cargo.toml` (`license = \"BSD-3-Clause\"`, repository `dropbox/rust-alloc-no-stdlib`).",
    "cssparser": "MPL-2.0: no Exhibit B (\"Incompatible With Secondary Licenses\") notice was found in the crate source; the unmodified crate source is available at the repository URL above.",
    "cssparser-macros": "MPL-2.0: no Exhibit B (\"Incompatible With Secondary Licenses\") notice was found in the crate source; the unmodified crate source is available at the repository URL above.",
    "dtoa-short": "MPL-2.0: no Exhibit B (\"Incompatible With Secondary Licenses\") notice was found in the crate source; the unmodified crate source is available at the repository URL above.",
    "dunce": "`CC0-1.0`, `MIT-0` and `Apache-2.0` are offered as alternatives; all three texts are included for completeness.",
    "fiat-crypto": "`BSD-1-Clause` is an alternative offered alongside MIT and Apache-2.0; its text is included for completeness.",
    "option-ext": "MPL-2.0: no Exhibit B (\"Incompatible With Secondary Licenses\") notice was found in the crate source; the unmodified crate source is available at the repository URL above.",
    "r-efi": "Tele-Drive relies on the MIT or Apache-2.0 alternatives offered by this crate; the `LGPL-2.1-or-later` alternative is not selected and its text is included for completeness only.",
    "ryu": "`BSL-1.0` here is the Boost Software License 1.0 (verified in the crate's `LICENSE-BOOST` file), not the Business Source License.",
    "selectors": "MPL-2.0: the published crate package contains no LICENSE file; the standard MPL-2.0 text is reproduced under [Mozilla Public License 2.0](#license-mpl-2-0). No Exhibit B (\"Incompatible With Secondary Licenses\") notice was found in the crate source; the unmodified crate source is available at the repository URL above.",
    "tauri-plugin": "The published crate package contains no standalone LICENSE file; copyright and SPDX identifiers are taken from the source file headers (`// Copyright 2019-2024 Tauri Programme within The Commons Conservancy`, `SPDX-License-Identifier: Apache-2.0`, `SPDX-License-Identifier: MIT`).",
    "unic-char-property": "The published crate package contains no standalone LICENSE file; copyright and license identifiers are taken from the source file headers (`// Copyright 2017 The UNIC Project Developers.`, Apache-2.0 or MIT).",
    "unic-char-range": "The published crate package contains no standalone LICENSE file; copyright and license identifiers are taken from the source file headers (`// Copyright 2017`/`2018` `The UNIC Project Developers.`, Apache-2.0 or MIT).",
    "unic-common": "The published crate package contains no standalone LICENSE file; copyright and license identifiers are taken from the source file headers (`// Copyright 2017 The UNIC Project Developers.`, Apache-2.0 or MIT).",
    "unic-ucd-ident": "The published crate package contains no standalone LICENSE file; copyright and license identifiers are taken from the source file headers (`// Copyright 2017`/`2017-2019 The UNIC Project Developers.`, Apache-2.0 or MIT).",
    "unic-ucd-version": "The published crate package contains no standalone LICENSE file; copyright and license identifiers are taken from the source file headers (`// Copyright 2017 The UNIC Project Developers.`, Apache-2.0 or MIT).",
    "webview2-com": "The published crate package contains no LICENSE file or copyright notice; license `MIT` is declared in Cargo.toml and upstream source is at <https://github.com/wravery/webview2-rs>.",
    "webview2-com-macros": "The published crate package contains no LICENSE file or copyright notice; license `MIT` is declared in Cargo.toml and upstream source is at <https://github.com/wravery/webview2-rs>.",
    "webview2-com-sys": "The published crate package contains no LICENSE file or copyright notice; license `MIT` is declared in Cargo.toml and upstream source is at <https://github.com/wravery/webview2-rs>. The `x64/`, `x86/` and `arm64/` directories contain WebView2Loader binaries/import libraries that are not redistributed by Tele-Drive.",
    "winfsp": "Statically linked into the desktop executable under LGPL-3.0-only; see [winfsp-rs bindings](#winfsp-rs-bindings-lgpl-30-only-statically-linked-into-tele-driveexe) above. The crate package contains no LICENSE file; its README \"Legal\" section states LGPLv3 and gives the WinFsp attribution `WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos` (<https://github.com/winfsp/winfsp>).",
    "winfsp-sys": "Statically linked into the desktop executable under LGPL-3.0-only; see [winfsp-rs bindings](#winfsp-rs-bindings-lgpl-30-only-statically-linked-into-tele-driveexe) above. The crate package contains no LICENSE file or copyright notice.",
}

# Verified copyright notices for crates whose published package omits a LICENSE
# file or copyright header. Values are (lines, provenance).
COPYRIGHT_OVERRIDES = {
    ("alloc-stdlib", "0.2.4"): (
        ["Copyright (c) 2016 Dropbox, Inc."],
        "LICENSE of companion crate `alloc-no-stdlib` 2.0.4 in the same repository `dropbox/rust-alloc-no-stdlib`",
    ),
}

# ---------------------------------------------------------------------------
# SPDX helpers
# ---------------------------------------------------------------------------


def normalize_spdx(raw: str) -> str:
    """Normalize Cargo's legacy slash license syntax (`MIT/Apache-2.0`) to OR."""
    value = raw.strip()
    if " OR " not in value and " AND " not in value and "/" in value:
        parts = [part.strip() for part in value.split("/")]
        value = " OR ".join(parts)
    value = re.sub(r"\s+", " ", value)
    return value


def license_atoms(expr: str) -> list[str]:
    """Return the individual SPDX license ids in a normalized expression."""
    cleaned = expr.replace("(", " ").replace(")", " ")
    atoms = []
    for piece in re.split(r"\s+(?:OR|AND)\s+", cleaned):
        piece = piece.strip()
        if piece and piece not in atoms:
            atoms.append(piece)
    return atoms


# ---------------------------------------------------------------------------
# Cargo metadata / cargo tree
# ---------------------------------------------------------------------------


def run_cargo(args: list[str]) -> str:
    proc = subprocess.run(
        ["cargo", *args],
        cwd=str(ROOT),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if proc.returncode != 0:
        raise SystemExit(
            "cargo " + " ".join(args) + " failed:\n" + (proc.stderr or proc.stdout).strip()
        )
    return proc.stdout


def load_cargo_metadata() -> dict:
    return json.loads(run_cargo(["metadata", "--format-version", "1", "--locked"]))


def load_windows_tree() -> set[tuple[str, str]]:
    """Return (name, version) pairs reachable for the Windows x64 MSVC target."""
    output = run_cargo(
        [
            "tree",
            "--locked",
            "--workspace",
            "--target",
            "x86_64-pc-windows-msvc",
            "-e",
            "normal,build",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ]
    )
    packages = set()
    for line in output.splitlines():
        line = line.strip()
        if not line:
            continue
        match = re.match(r"^(\S+) v([^\s(]+)", line)
        if match:
            packages.add((match.group(1), match.group(2)))
    if not packages:
        raise SystemExit("cargo tree produced no packages")
    return packages


# ---------------------------------------------------------------------------
# Copyright notice extraction from crate packages
# ---------------------------------------------------------------------------

LICENSE_FILE_RE = re.compile(r"(?i)^(licen[cs]e|copying|notice|unlicense)(?:$|[._-])")
LICENSE_SOURCE_EXT_RE = re.compile(
    r"(?i)\.(rs|toml|json|lock|js|ts|py|ps1|sh|cmd|bat|yml|yaml|c|h|cpp|hpp)$"
)
NOTICE_START_RE = re.compile(
    r"(?i)^(?:portions\s+)?(?:copyright\b|©|\(c\)\s*(?:19|20)\d\d|\(c\)\s*copyright\b)"
)
BOILERPLATE_RE = re.compile(
    r"(?i)\b(?:permission notice|above copyright|the above copyright|copyright holder|"
    r"copyright holders|copyright law|copyrighted|copyright owner|copyright owners|"
    r"copyright license|copyright and this permission|copyright or |copyright to |"
    r"copyright in |copyright of |copyright interest|copyright, patent|copyright protection|"
    r"copyrightable|copyright statements?|copyright notice|copyright permission|"
    r"copyright disclaimer|retain the above|must retain|is hereby granted|"
    r"provided that|arising from|liable|warrant|damages|infring|misrepresent|redistribution|"
    r"source code|binary form|endorse|royalt|patent|trademark|copy of|copy, modify|use, copy|"
    r"disclaim|is free and unencumbered|free software foundation|gnu (?:general|lesser) public|"
    r"mozilla public|apache license|boost software|creative commons|licensed under|the name of|"
    r"prior written|public domain|general public license|except as contained|the origin of|"
    r"altered source|this notice may not)\b|\[yyyy\]|\{yyyy\}|<year>|and/or|applicable law|"
    r"other than as|by exercising|prohibited|original code"
)


def clean_notice_line(line: str) -> str:
    text = line.replace("\r", "").strip()
    text = re.sub(r"^(?://[/!]?|#+|/\*+|\*+|;+|--|>+)\s*", "", text)
    text = re.sub(r"\s*\*+/\s*$", "", text)
    text = re.sub(r"\s+", " ", text).strip()
    return text


def is_copyright_notice(text: str) -> bool:
    if not text or len(text) > 220 or text.endswith(":"):
        return False
    if not NOTICE_START_RE.match(text):
        return False
    if BOILERPLATE_RE.search(text):
        return False
    return True


def is_license_filename(name: str) -> bool:
    return bool(LICENSE_FILE_RE.match(name)) and not bool(LICENSE_SOURCE_EXT_RE.search(name))


def iter_license_files(crate_dir: Path) -> list[Path]:
    """Top-level license files of a crate, or nested ones if none are top-level."""
    top = []
    try:
        entries = sorted(os.listdir(crate_dir))
    except OSError:
        return []
    for name in entries:
        path = crate_dir / name
        if path.is_file() and is_license_filename(name):
            top.append(path)
    if top:
        return top
    nested = []
    for base, dirs, files in os.walk(crate_dir):
        dirs[:] = sorted(d for d in dirs if d not in (".git", "target"))
        if Path(base) == crate_dir:
            continue
        for name in sorted(files):
            if is_license_filename(name):
                nested.append(Path(base) / name)
    return nested


def extract_copyrights_from_license_files(crate_dir: Path) -> tuple[list[str], list[str]]:
    found: set[str] = set()
    files: list[str] = []
    for path in iter_license_files(crate_dir):
        try:
            text = path.read_bytes().decode("utf-8", errors="replace")
        except OSError:
            continue
        files.append(path.relative_to(crate_dir).as_posix())
        for line in text.splitlines():
            if line.lstrip().startswith("PackageCopyrightText:"):
                value = line.split(":", 1)[1].strip()
                if value:
                    found.add(value)
                continue
            candidate = clean_notice_line(line)
            if is_copyright_notice(candidate):
                found.add(candidate)
    return sorted(found), files


def extract_copyrights_from_source_headers(crate_dir: Path) -> list[str]:
    """Extract copyright notices from the first lines of Rust source files.

    Wrapped notices (for example a header line ending in ``See the`` or ``All``)
    are joined with the following comment line so the recorded notice is complete.
    """
    found: set[str] = set()
    dangling = ("All", "See the", "See", "COPYRIGHT", "and", "or", "the", "of", ",")
    for base, dirs, files in os.walk(crate_dir):
        dirs[:] = sorted(
            d for d in dirs if d not in (".git", "target", "tests", "benches", "examples")
        )
        for name in sorted(files):
            if not name.endswith(".rs"):
                continue
            path = Path(base) / name
            try:
                lines = path.read_bytes().decode("utf-8", errors="replace").splitlines()
            except OSError:
                continue
            index = 0
            while index < min(len(lines), 20):
                line = lines[index]
                index += 1
                if "SPDX" in line:
                    continue
                candidate = clean_notice_line(line)
                if not candidate or not is_copyright_notice(candidate):
                    continue
                while candidate.endswith(dangling) and index < len(lines) and index < 26:
                    extra = clean_notice_line(lines[index])
                    index += 1
                    if not extra:
                        break
                    candidate = re.sub(r"\s+", " ", candidate + " " + extra).strip()
                if not candidate.endswith(dangling) and is_copyright_notice(candidate):
                    found.add(candidate)
    return sorted(found)


# ---------------------------------------------------------------------------
# Curated native / platform sections
# ---------------------------------------------------------------------------


def build_header() -> str:
    return f"""# Third-Party Notices

Tele-Drive itself is licensed under the GNU General Public License v3.0
(`GPL-3.0-only`); see the repository `LICENSE` file (the complete GPLv3 text is
also reproduced in [GNU General Public License v3.0](#license-gpl-3-0) below).
Tele-Drive release packages include or depend on the following third-party
components, which remain under their own licenses. This file is bundled with
the NSIS installer (installed under the application resources directory as
`THIRD-PARTY-NOTICES.md`), at the root of the portable ZIP, and for the
standalone CLI executable in the `licenses/` folder and in
`tele-drive-<version>-x64-cli-with-licenses.zip`.

Sections for native binaries and platform components are curated in
`scripts/generate-third-party-notices.py`; the frontend, Rust crate and license
text sections are generated by running (Python 3 standard library only):

```sh
python scripts/generate-third-party-notices.py
```

Do not edit the generated sections by hand. `--check` verifies that this file
matches the generator output. All 550 third-party crates resolved by
`cargo metadata --locked` are listed, including crates for non-Windows targets;
license texts shared by several components are reproduced once and linked.
"""


def build_native_sections() -> str:
    bsl = LICENSE_TEXTS["bsl_1_0"]
    zlib_body = LICENSE_TEXTS["zlib_body"]
    return f"""## Native third-party binaries

The following native DLLs are distributed with Tele-Drive (at the root of the
portable ZIP and under `tdlib/` in the NSIS installer). The pinned tdlib-rs
Windows archive ships no license files, so the required notices are reproduced
below.

### TDLib 1.8.61

- Component: `tdjson.dll`.
- Source: <https://github.com/tdlib/td> at commit
  `11e254af695060d8890024dd7faa1cc2d6685ef8`, distributed by
  <https://github.com/FedericoBruzzone/tdlib-rs/releases/tag/v1.4.0>.
- Version evidence: the pinned archive's `tdjson.pc` and
  `TdConfigVersion.cmake` report `1.8.61`, and the binary contains the string
  `1.8.61`.
- License: Boost Software License 1.0 (BSL-1.0).
- Copyright/attribution: TDLib is the open-source library from the upstream
  project above. The published archive and `tdjson.dll` do not embed a
  copyright or license string; the BSL-1.0 text below is the complete license
  notice required by that license.
- Note: `tdjson.dll` also contains statically linked OpenSSL 3.6.1 and zlib
  1.3.1 code (see the OpenSSL and zlib sections below).

```text
{bsl}
```

### OpenSSL 3.6.1

- Components: `libcrypto-3-x64.dll`, `libssl-3-x64.dll`, and `legacy.dll` (the
  OpenSSL **legacy provider** module; `legacy.dll` imports
  `libcrypto-3-x64.dll` and is not a TDLib component).
- Source: OpenSSL 3.6.1 Windows build (`x64-windows-release-rel` vcpkg build
  paths embedded in the DLLs) distributed in the pinned tdlib-rs archive;
  upstream project <https://github.com/openssl/openssl>, license page
  <https://www.openssl.org/source/license.html>.
- Version evidence: the PE version resources of all three DLLs report
  `FileVersion`/`ProductVersion` `3.6.1`, `ProductName` `The OpenSSL Toolkit`,
  `CompanyName` `The OpenSSL Project, https://www.openssl.org/` and
  `FileDescription` `OpenSSL library`. Embedded strings include
  `OpenSSL 3.6.1 27 Jan 2026` and the vcpkg build path
  `C:\\vcpkg\\buildtrees\\openssl\\x64-windows-release-rel`; `legacy.dll` embeds
  `OpenSSL Legacy Provider`, `provider=legacy` and `legacy.dll`, and
  `libssl-3-x64.dll` imports `libcrypto-3-x64.dll`.
- Copyright: `Copyright 1998-2026 The OpenSSL Authors. All rights reserved.`
  (the `LegalCopyright` value of the PE version resource of each OpenSSL DLL).
- License: Apache License 2.0. The complete license text is reproduced in
  [Apache License 2.0](#license-apache-2-0) below; OpenSSL 3.x upstream
  `LICENSE.txt` is the Apache License 2.0.
- Note: `tdjson.dll` also embeds OpenSSL 3.6.1 code statically (strings
  `OpenSSL 3.6.1 27 Jan 2026` and `x64-windows-static-release-rel` build paths,
  and its import table does not reference the separate OpenSSL DLLs); the same
  copyright and Apache-2.0 terms apply to that copy.

### zlib 1.3.1

- Component: `zlib1.dll` (shipped in the same pinned tdlib-rs Windows archive)
  and statically linked zlib 1.3.1 code inside `tdjson.dll`. `zlib1.dll` is not
  an OpenSSL or TDLib component.
- Source: zlib 1.3.1 Windows build (`x64-windows-release-rel` vcpkg build path
  embedded in the DLL) distributed in the pinned tdlib-rs archive; upstream
  project <https://zlib.net/>.
- Version and copyright: the PE version resource of `zlib1.dll` reports
  `FileVersion`/`ProductVersion` `1.3.1`, `ProductName` `zlib`,
  `FileDescription` `zlib data compression library` and `LegalCopyright`
  `(C) 1995-2022 Jean-loup Gailly & Mark Adler`. Embedded strings in
  `zlib1.dll` (and `tdjson.dll`) report
  `deflate 1.3.1 Copyright 1995-2024 Jean-loup Gailly and Mark Adler` and
  `inflate 1.3.1 Copyright 1995-2024 Mark Adler`; the zlib 1.3.1 license
  copyright line is `Copyright (C) 1995-2024 Jean-loup Gailly and Mark Adler`.
- License: zlib License.

```text
Copyright (C) 1995-2024 Jean-loup Gailly and Mark Adler

{zlib_body}
```
"""


def build_winfsp_external_section() -> str:
    return """## WinFsp (optional external component, not bundled)

- Component: WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos.
- Source: <https://github.com/winfsp/winfsp>; official downloads:
  <https://winfsp.dev/>.
- License: GNU General Public License v3.0 with the WinFsp FLOSS exception
  (upstream `License.txt` for release `v2.2`:
  <https://github.com/winfsp/winfsp/blob/v2.2/License.txt>). The delay-loaded
  import library bundled with `winfsp-sys 0.12.2+winfsp-2.1` targets WinFsp 2.1;
  WinFsp 2.x releases use the same FLOSS exception terms.
- Use: drive-letter mounting is optional and requires WinFsp. Tele-Drive does
  not bundle, redistribute or automatically install WinFsp. Settings → Drive
  letter displays the WinFsp copyright notice and links to the WinFsp
  repository, and the missing-component flow opens the official download page
  at <https://winfsp.dev/>. Users install and license WinFsp separately under
  its own terms; uninstalling Tele-Drive does not remove a system-wide WinFsp
  installation.
"""


def build_winfsp_rs_section() -> str:
    return """## winfsp-rs bindings (LGPL-3.0-only, statically linked into Tele-Drive.exe)

**Notice under GNU LGPL v3 section 4(a):** the Tele-Drive desktop executable
(`Tele-Drive.exe`, built from the `tele-drive-desktop` package) incorporates
the `winfsp` and `winfsp-sys` Rust crates from the **winfsp-rs** project,
statically compiled into the executable. Those crates are licensed under the
**GNU Lesser General Public License version 3 only (`LGPL-3.0-only`)**, and the
winfsp-rs library and its use are governed by LGPLv3. Tele-Drive as a whole is
distributed under `GPL-3.0-only`; LGPLv3 is compatible with GPLv3 for the
combined work, and the combined work is distributed under the GPLv3 terms.

This section is separate from **WinFsp itself** (see "WinFsp (optional external
component, not bundled)" above): WinFsp is the file-system driver/DLL installed
separately by the user, while winfsp-rs is the Rust binding library compiled
into Tele-Drive. Tele-Drive does not ship any WinFsp DLL or installer.

| Crate | Version | License | Upstream repository | Compiled into |
| --- | --- | --- | --- | --- |
| `winfsp` | `0.13.3+winfsp-2.1` | `LGPL-3.0-only` | <https://github.com/SnowflakePowered/winfsp-rs> | `tele-drive-desktop.exe` (`Tele-Drive.exe`) via the `mount` feature |
| `winfsp-sys` | `0.12.2+winfsp-2.1` | `LGPL-3.0-only` | <https://github.com/SnowflakePowered/winfsp-rs> | same |

- Copyright/attribution: neither crate package contains a separate copyright
  holder line (their `Cargo.toml` declares `license = "LGPL-3.0-only"` and the
  repository above). The `winfsp` crate `README.md` ("Legal" section) states
  that winfsp-rs is licensed under the GNU Lesser General Public License
  version 3 and gives the attribution `WinFsp - Windows File System Proxy,
  Copyright (C) Bill Zissimopoulos` (<https://github.com/winfsp/winfsp>);
  copyright in winfsp-rs itself belongs to the winfsp-rs contributors at the
  upstream repository. The WinFsp headers and import library bundled inside
  the `winfsp-sys` package (`winfsp/`, `.gitrev`
  `5251dcbce93a334cc2b69565eb43de42eeaa2a64`) remain part of upstream WinFsp
  (GPLv3 with the FLOSS exception); no WinFsp DLL is redistributed by
  Tele-Drive.
- License texts: the complete LGPL-3.0-only text is reproduced in
  [GNU Lesser General Public License v3.0](#license-lgpl-3-0), and the complete
  GNU GPL v3 text that LGPLv3 incorporates by reference is reproduced in
  [GNU General Public License v3.0](#license-gpl-3-0). A copy of the GPLv3 is
  also shipped as `LICENSE` in every Tele-Drive package and source archive.
- Which binary contains it: only the desktop executable (`Tele-Drive.exe` in the
  installer and portable ZIP). The standalone CLI artifact
  `tele-drive-<version>-x64-cli.exe` is built with default CLI features
  (`mount` disabled) and does not link the `winfsp` or `winfsp-sys` crates.
- Modifications: the `winfsp` and `winfsp-sys` crates are compiled unmodified
  from the exact crates.io versions pinned in `Cargo.lock`
  (`winfsp 0.13.3+winfsp-2.1`, `winfsp-sys 0.12.2+winfsp-2.1`).

### Corresponding source and rebuilding with a modified winfsp-rs

LGPLv3 section 4(d)(0) requires that recipients of the combined work can modify
the library and recombine it with the application. Rust statically links crate
code into the executable, so there is no runtime shared-library replacement
step; the equivalent of relinking is rebuilding Tele-Drive from source with a
modified or replacement winfsp-rs crate:

1. Obtain the Corresponding Source for this Tele-Drive release: the source
   repository at <https://github.com/one-ea/Tele-Drive> at the matching release
   version and any source archive published alongside the binaries for the same
   version. It contains `Cargo.toml`, `Cargo.lock`, `src-tauri/`, `crates/`,
   `scripts/`, `package.json`, `package-lock.json` and this
   `THIRD-PARTY-NOTICES.md`, which is sufficient to rebuild the binaries. The
   exact unmodified crate sources are the crates.io packages pinned in
   `Cargo.lock` (Cargo fetches them automatically during a build); the
   `winfsp-rs` sources are also published at
   <https://github.com/SnowflakePowered/winfsp-rs> and on crates.io.
2. Modify the `winfsp` and/or `winfsp-sys` crate sources, or write replacement
   crates with the same interface, in a local directory outside this workspace.
3. Point Cargo at your copies by adding a patch section to the workspace
   `Cargo.toml` at the repository root, for example:

   ```toml
   [patch.crates-io]
   winfsp = { path = "../winfsp-rs/winfsp" }
   winfsp-sys = { path = "../winfsp-rs/winfsp-sys" }
   ```

   If your replacement changes the crate name or version, update the optional
   `winfsp` dependency and the `mount = ["dep:winfsp"]` feature in
   `crates/cli/Cargo.toml` accordingly.
4. Rebuild the desktop application with the standard MSVC Rust toolchain:
   `npm ci`, `npm run build`, then `cargo build --release -p tele-drive-desktop`
   (or `npm run tauri -- build --bundles nsis`, or
   `scripts/package-release.ps1` for a full release). The resulting
   `target/release/tele-drive-desktop.exe` (packaged as `Tele-Drive.exe`) is
   linked with your modified winfsp-rs code.
"""


def build_prerequisites_section() -> str:
    return """## System prerequisites not bundled

- **WinFsp** is required only for optional drive-letter mounting and is not
  bundled (see above). The Rust `winfsp`/`winfsp-sys` bindings that are compiled
  into `Tele-Drive.exe` are covered in their own section above.
- **Microsoft Visual C++ 2015-2022 Redistributable (x64)** is required for
  TDLib and is not bundled. Tele-Drive reminds users to install it separately
  when it is missing (<https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist>;
  license terms: <https://visualstudio.microsoft.com/license-terms/>).
- **Microsoft Edge WebView2 Runtime** is required by the desktop shell. The
  NSIS installer uses Tauri's WebView2 download bootstrapper when the runtime
  is missing; it is not embedded in the Tele-Drive installer.
"""


def build_tauri_nsis_section() -> str:
    mit = LICENSE_TEXTS["mit"]
    body = mit.split("Copyright (c) <copyright holders>\n\n", 1)[1]
    return f"""## Tauri NSIS template and translations

`src-tauri/nsis/installer.nsi` and `src-tauri/nsis/languages/` adapt the
[Tauri CLI 2.11.5 NSIS sources](https://github.com/tauri-apps/tauri/tree/tauri-cli-v2.11.5/crates/tauri-bundler/src/bundle/windows/nsis)
under the [MIT license](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.11.5/LICENSE_MIT).

```text
Copyright (c) 2017 - Present Tauri Apps Contributors

{body}
```
"""


# ---------------------------------------------------------------------------
# Frontend bundled packages (read from node_modules)
# ---------------------------------------------------------------------------


def normalize_repo_url(value) -> str:
    if isinstance(value, dict):
        value = value.get("url", "")
    if not isinstance(value, str):
        return ""
    url = value.strip()
    if url.startswith("git+"):
        url = url[4:]
    if url.startswith("git://"):
        url = "https://" + url[len("git://"):]
    if url.endswith(".git"):
        url = url[:-4]
    return url


def code_span(text: str) -> str:
    text = text.strip()
    if "`" in text:
        return "`` " + text + " ``"
    return "`" + text + "`"


def build_frontend_section() -> str:
    api_dir = ROOT / "node_modules" / "@tauri-apps" / "api"
    dialog_dir = ROOT / "node_modules" / "@tauri-apps" / "plugin-dialog"
    for directory in (api_dir, dialog_dir):
        if not (directory / "package.json").is_file():
            raise SystemExit(
                f"Missing {directory}/package.json. Run 'npm ci' before generating the notices."
            )

    api_pkg = json.loads((api_dir / "package.json").read_text(encoding="utf-8"))
    dialog_pkg = json.loads((dialog_dir / "package.json").read_text(encoding="utf-8"))

    api_mit_path = api_dir / "LICENSE_MIT"
    api_apache_path = api_dir / "LICENSE_APACHE-2.0"
    dialog_spdx_path = dialog_dir / "LICENSE.spdx"
    for path in (api_mit_path, api_apache_path, dialog_spdx_path):
        if not path.is_file():
            raise SystemExit(f"Missing frontend license file: {path}")

    api_mit = api_mit_path.read_bytes().decode("utf-8-sig").replace("\r\n", "\n").rstrip()
    apache_text = api_apache_path.read_bytes().decode("utf-8-sig")
    if "Apache License" not in apache_text or "Version 2.0" not in apache_text:
        raise SystemExit(f"Unexpected content in {api_apache_path}")
    api_copyright_lines = [
        clean_notice_line(line)
        for line in api_mit.splitlines()
        if is_copyright_notice(clean_notice_line(line))
    ]
    if not api_copyright_lines:
        raise SystemExit(f"No copyright line found in {api_mit_path}")

    spdx_text = dialog_spdx_path.read_bytes().decode("utf-8-sig")
    dialog_copyrights = re.findall(r"(?m)^PackageCopyrightText:\s*(.+)$", spdx_text)
    if not dialog_copyrights:
        raise SystemExit(f"No PackageCopyrightText found in {dialog_spdx_path}")

    mit_template = LICENSE_TEXTS["mit"]
    mit_body = mit_template.replace("MIT License\n\nCopyright (c) <copyright holders>\n\n", "", 1)
    dialog_mit = (
        "MIT License\n\nCopyright (c) "
        + dialog_copyrights[0].strip()
        + "\n\n"
        + mit_body
    )

    api_repo = normalize_repo_url(api_pkg.get("repository")) or "https://github.com/tauri-apps/tauri"
    dialog_repo = normalize_repo_url(dialog_pkg.get("repository")) or "https://github.com/tauri-apps/plugins-workspace"

    lines = [
        "## Frontend bundled packages",
        "",
        "The desktop frontend (`dist/assets/*.js`) bundles the JavaScript runtime code of",
        "the two npm packages below. They are the only runtime `dependencies` in",
        "`package.json`. Build- and test-only `devDependencies` (Vite, Rollup, esbuild,",
        "PostCSS, TypeScript, Playwright, the Tauri CLI and their optional platform",
        "binaries) are used at build time only and are not included in distributed",
        "binaries, so they are not listed here. Values below are read from `node_modules`",
        "by the generator.",
        "",
        f"### @tauri-apps/api {api_pkg['version']}",
        "",
        f"- License: `{api_pkg['license']}` (`node_modules/@tauri-apps/api/package.json`).",
        f"- Copyright: {', '.join(code_span(line) for line in api_copyright_lines)} (`node_modules/@tauri-apps/api/LICENSE_MIT`).",
        f"- Source: <{api_repo}>.",
        "- License texts: Apache License 2.0 is reproduced in [Apache License 2.0](#license-apache-2-0); the MIT license text is reproduced verbatim below.",
        "",
        "```text",
        api_mit,
        "```",
        "",
        f"### @tauri-apps/plugin-dialog {dialog_pkg['version']}",
        "",
        f"- License: `{dialog_pkg['license']}` (`node_modules/@tauri-apps/plugin-dialog/package.json`).",
        f"- Copyright: {', '.join(code_span(line) for line in dialog_copyrights)} (`PackageCopyrightText` in `node_modules/@tauri-apps/plugin-dialog/LICENSE.spdx`).",
        f"- Source: <{dialog_repo}>.",
        "- License texts: Apache License 2.0 is reproduced in [Apache License 2.0](#license-apache-2-0); the MIT license text for this package's copyright notice is below.",
        "",
        "```text",
        dialog_mit,
        "```",
        "",
    ]
    return "\n".join(lines)


# ---------------------------------------------------------------------------
# Rust dependencies (cargo metadata)
# ---------------------------------------------------------------------------


def version_sort_key(version: str):
    heads = re.split(r"([0-9]+)", version)
    return tuple((0, int(part)) if part.isdigit() else (1, part) for part in heads if part)


def build_rust_section(metadata: dict, windows_tree: set[tuple[str, str]]) -> str:
    workspace_ids = set(metadata["workspace_members"])
    packages = [pkg for pkg in metadata["packages"] if pkg["id"] not in workspace_ids]
    packages.sort(
        key=lambda pkg: (pkg["name"].lower(), pkg["name"], version_sort_key(pkg["version"]))
    )

    if len(packages) != 550:
        print(
            f"warning: cargo metadata resolved {len(packages)} third-party packages (expected 550)",
            file=sys.stderr,
        )

    for pkg in packages:
        if not pkg.get("license"):
            raise SystemExit(f"Package {pkg['name']} {pkg['version']} has no license field")
        if pkg.get("license_file"):
            raise SystemExit(
                f"Package {pkg['name']} {pkg['version']} uses license-file; handle it explicitly"
            )

    all_expr: dict[str, int] = {}
    win_expr: dict[str, int] = {}
    win_count = 0
    entries: list[str] = []
    crates_without_license_file: list[str] = []
    crates_without_copyright: list[str] = []

    for pkg in packages:
        name = pkg["name"]
        version = pkg["version"]
        raw = pkg["license"].strip()
        expr = normalize_spdx(raw)
        all_expr[expr] = all_expr.get(expr, 0) + 1
        in_win = (name, version) in windows_tree
        if in_win:
            win_count += 1
            win_expr[expr] = win_expr.get(expr, 0) + 1

        manifest_path = Path(pkg["manifest_path"])
        crate_dir = manifest_path.parent
        copyrights, license_files = extract_copyrights_from_license_files(crate_dir)
        if not license_files:
            crates_without_license_file.append(f"{name} {version}")
        if copyrights:
            copyright_detail = (
                "from " + ", ".join(f"`{item}`" for item in license_files)
                if license_files
                else ""
            )
        else:
            copyrights = extract_copyrights_from_source_headers(crate_dir)
            copyright_detail = "from source file headers"
        override = COPYRIGHT_OVERRIDES.get((name, version))
        if override:
            copyrights = list(override[0])
            copyright_detail = "source: " + override[1]

        atoms = license_atoms(expr)
        for atom in atoms:
            if atom not in ATOM_TO_FAMILY:
                raise SystemExit(f"Unmapped license atom {atom!r} for {name} {version}")

        header = f"- **{name} {version}** — SPDX: `{expr}`"
        if expr != raw:
            header += f" (declared in `Cargo.toml` as `{raw}`)"
        header += f" — Windows x64 build: {'yes' if in_win else 'no'} — Repository: "
        repo = (pkg.get("repository") or "").strip()
        header += f"<{repo}>" if repo else "(none declared in `Cargo.toml`)"
        entry_lines = [header]

        if copyrights:
            detail = f" ({copyright_detail})" if copyright_detail else ""
            entry_lines.append(
                "  - Copyright: "
                + "; ".join(code_span(item) for item in copyrights)
                + detail
            )
        elif pkg.get("authors"):
            entry_lines.append(
                "  - Authors (Cargo.toml metadata; no copyright line bundled): "
                + "; ".join(code_span(str(author).strip()) for author in pkg["authors"])
            )
            crates_without_copyright.append(f"`{name} {version}` (Cargo.toml authors only)")
        else:
            entry_lines.append(
                "  - Copyright: no copyright notice is bundled in the published crate package."
            )
            crates_without_copyright.append(f"`{name} {version}` (no notice bundled)")

        entry_lines.append(
            "  - License texts: "
            + ", ".join(f"[{atom}](#{ATOM_TO_FAMILY[atom][1]})" for atom in atoms)
        )

        if name in CRATE_NOTES:
            entry_lines.append("  - Note: " + CRATE_NOTES[name])

        entries.append("\n".join(entry_lines))

    scope_text = f"""### Scope and generation

`cargo metadata --format-version 1 --locked` resolves {len(metadata['packages'])} packages:
{len(workspace_ids)} Tele-Drive workspace members (`tele-drive-core`, `tele-drive-cli`,
`tele-drive-desktop`, all `GPL-3.0-only`, not listed below) and **{len(packages)}
third-party crates** from crates.io. Of those, **{win_count}** are reachable in the
Windows x64 (`x86_64-pc-windows-msvc`) `normal` + `build` dependency tree (which
includes build scripts and proc-macros); the remaining **{len(packages) - win_count}**
are platform-specific dependencies for other targets (Linux, macOS, Android, UEFI,
etc.) and are not compiled into Windows release binaries. All {len(packages)} are
listed below so that the notices also cover every `Cargo.lock` dependency in the
source distribution.

- None of the {len(packages)} crates uses Cargo's `license_file` field; every crate declares
  an SPDX license expression in `Cargo.toml` (legacy slash expressions such as
  `MIT/Apache-2.0` are normalized to `OR`, with the declared string shown when it
  differs from the normalized expression).
- {len(crates_without_license_file)} crates publish no top-level
  `LICENSE*`/`COPYING*`/`NOTICE*` file in the crates.io package. For those, copyright
  notices were taken from nested license files, source file headers, `Cargo.toml`
  authors metadata, or the verified overrides documented in the generator
  (`CRATE_NOTES` / `COPYRIGHT_OVERRIDES`). Every such crate is still covered by its
  SPDX license expression and the full license texts at the end of this section.
- {len(crates_without_copyright)} crates have no copyright line in bundled license files or
  source file headers; their entries list `Cargo.toml` authors metadata where present,
  or state that no copyright notice is bundled in the published package.
- The two `LGPL-3.0-only` crates (`winfsp`, `winfsp-sys`) are statically linked into
  the desktop executable; see [winfsp-rs bindings](#winfsp-rs-bindings-lgpl-30-only-statically-linked-into-tele-driveexe).
  Five `MPL-2.0` crates (`cssparser`, `cssparser-macros`, `dtoa-short`, `option-ext`,
  `selectors`) are unmodified; their source is available at the repository URLs above
  and the full MPL-2.0 text is reproduced below.
- No license expression in the dependency graph is incompatible with GPL-3.0-only.
  Crates that offer several alternatives (`r-efi`, `dunce`, `fiat-crypto`, `adler2`)
  still have all alternative license texts reproduced for completeness.
"""

    summary_rows = []
    for expr, count in sorted(all_expr.items(), key=lambda item: (-item[1], item[0])):
        summary_rows.append(f"| `{expr}` | {count} | {win_expr.get(expr, 0)} |")
    summary = f"""### License expression summary

| Normalized license expression | Third-party crates (all) | Windows x64 build tree |
| --- | ---: | ---: |
{chr(10).join(summary_rows)}
| **Total** | **{sum(all_expr.values())}** | **{sum(win_expr.values())}** |
"""

    license_sections = [
        "### License texts",
        "",
        "The complete license text for every license family referenced by the crates",
        "above (and by the native/frontend components) is reproduced once below. Crate",
        "entries link to the applicable texts; per-crate copyright notices are listed in",
        "the crate entries.",
        "",
    ]
    for key, atom, anchor, title in FAMILIES:
        license_sections.extend(build_license_section(key, atom, anchor, title))

    header_and_summary = "\n".join(
        [
            "## Rust dependencies",
            "",
            scope_text.rstrip(),
            "",
            summary.rstrip(),
            "",
            "### Third-party crate notices",
            "",
            f"The {len(packages)} crates are listed in deterministic alphabetical order by name and",
            "version. Each entry gives the normalized SPDX expression, the Windows x64 build-tree",
            "membership, the upstream repository URL, the copyright notice(s) and links to the",
            "full license texts below.",
            "",
        ]
    )
    entries_text = "\n\n".join(entries)
    texts_text = "\n".join(license_sections).rstrip()
    return "\n".join(
        [
            header_and_summary,
            entries_text,
            "",
            texts_text,
            "",
        ]
    )


def build_license_section(key: str, atom: str, anchor: str, title: str) -> list[str]:
    gpl_text = LICENSE_TEXTS["gpl_3_0"]
    intro = {
        "mit": (
            "MIT License terms. Applies to every crate above that lists `MIT`; the copyright "
            "notices listed in the individual crate entries (and the frontend package notices "
            "above) apply."
        ),
        "apache_2_0": (
            "Apache License 2.0. Applies to OpenSSL 3.6.1, the bundled frontend packages and "
            "every crate above that lists `Apache-2.0`."
        ),
        "apache_llvm": (
            "The Apache License 2.0 (reproduced above) plus the LLVM exception below. Applies "
            "to crates listing `Apache-2.0 WITH LLVM-exception` (present only in non-Windows "
            "target dependencies)."
        ),
        "bsd_3_clause": (
            "BSD 3-Clause License terms. Applies to every crate above that lists `BSD-3-Clause`."
        ),
        "bsd_1_clause": (
            "BSD 1-Clause License, reproduced verbatim from `fiat-crypto` 0.2.9 `LICENSE-BSD-1` "
            "(the only crate offering this alternative; Tele-Drive relies on its MIT/Apache-2.0 "
            "alternatives)."
        ),
        "isc": (
            "ISC License terms. Applies to every crate above that lists `ISC`."
        ),
        "mpl_2_0": (
            "Mozilla Public License 2.0. Applies to `cssparser` 0.36.0, `cssparser-macros` 0.6.1, "
            "`dtoa-short` 0.3.5, `option-ext` 0.2.0 and `selectors` 0.36.1. These crates are "
            "unmodified and their source is available at the repository URLs listed above "
            "(crates.io packages are pinned in `Cargo.lock`). No Exhibit B (\"Incompatible With "
            "Secondary Licenses\") notice was found in their source files."
        ),
        "unicode_3_0": (
            "Unicode License V3, reproduced from `unicode-ident` 1.0.27 `LICENSE-UNICODE`. Applies "
            "to every crate above that lists `Unicode-3.0`; the copyright line in each crate's "
            "packaged copy is listed in its crate entry (for example `Copyright © 2020-2024 "
            "Unicode, Inc.`)."
        ),
        "zlib": (
            "zlib License terms. Applies to every crate above that lists `Zlib`; the copyright "
            "notices listed in the individual crate entries apply."
        ),
        "unlicense": (
            "The Unlicense. Applies to every crate above that lists `Unlicense`."
        ),
        "zero_bsd": (
            "Zero-Clause BSD (0BSD), reproduced verbatim from `adler2` 2.0.1 `LICENSE-0BSD`; the "
            "copyright notice in the crate entry applies."
        ),
        "cc0_1_0": (
            "Creative Commons CC0 1.0 Universal, reproduced verbatim from `dunce` 1.0.5 `LICENSE` "
            "(one of the three alternatives offered by that crate)."
        ),
        "mit_0": (
            "MIT No Attribution (MIT-0), standard SPDX license text (included because `dunce` "
            "offers MIT-0 as an alternative; Tele-Drive relies on CC0-1.0 or Apache-2.0)."
        ),
        "bsl_1_0": (
            "Boost Software License 1.0. Applies to TDLib 1.8.61 (`tdjson.dll`) and to `ryu` "
            "1.0.23 (`LICENSE-BOOST`), where `BSL-1.0` means this Boost license and not the "
            "Business Source License."
        ),
        "lgpl_3_0": (
            "GNU Lesser General Public License v3.0. Applies to `winfsp` 0.13.3+winfsp-2.1 and "
            "`winfsp-sys` 0.12.2+winfsp-2.1 (winfsp-rs). LGPLv3 incorporates the terms of GNU "
            "GPL v3, which is reproduced in full in the next section."
        ),
        "gpl_3_0": (
            "GNU General Public License v3.0. This is the license of Tele-Drive itself (`LICENSE`), "
            "reproduced here verbatim so this notices file is self-contained, and it is the GPLv3 "
            "text incorporated by LGPLv3 for the winfsp-rs crates."
        ),
        "lgpl_2_1": (
            "GNU Lesser General Public License v2.1. Included for completeness because `r-efi` "
            "5.3.0 and 7.2.0 offer `LGPL-2.1-or-later` alongside MIT and Apache-2.0; Tele-Drive "
            "relies on the MIT/Apache-2.0 alternatives."
        ),
    }[key]

    if key == "mit":
        text = LICENSE_TEXTS["mit"]
    elif key == "apache_2_0":
        text = LICENSE_TEXTS["apache_2_0"]
    elif key == "apache_llvm":
        text = LICENSE_TEXTS["llvm_exception"]
    elif key == "bsd_3_clause":
        text = LICENSE_TEXTS["bsd_3_clause"]
    elif key == "bsd_1_clause":
        text = LICENSE_TEXTS["bsd_1_clause"]
    elif key == "isc":
        text = LICENSE_TEXTS["isc"]
    elif key == "mpl_2_0":
        text = LICENSE_TEXTS["mpl_2_0"]
    elif key == "unicode_3_0":
        text = LICENSE_TEXTS["unicode_3_0"]
    elif key == "zlib":
        text = "Copyright (C) <year> <copyright holders>\n\n" + LICENSE_TEXTS["zlib_body"]
    elif key == "unlicense":
        text = LICENSE_TEXTS["unlicense"]
    elif key == "zero_bsd":
        text = LICENSE_TEXTS["zero_bsd"]
    elif key == "cc0_1_0":
        text = LICENSE_TEXTS["cc0_1_0"]
    elif key == "mit_0":
        text = LICENSE_TEXTS["mit_0"]
    elif key == "bsl_1_0":
        text = LICENSE_TEXTS["bsl_1_0"]
    elif key == "lgpl_3_0":
        text = LICENSE_TEXTS["lgpl_3_0"]
    elif key == "gpl_3_0":
        text = gpl_text
    elif key == "lgpl_2_1":
        text = LICENSE_TEXTS["lgpl_2_1"]
    else:
        raise AssertionError(key)

    return [
        f'<a id="{anchor}"></a>',
        f"#### {title}",
        "",
        intro,
        "",
        "```text",
        text,
        "```",
        "",
    ]


# ---------------------------------------------------------------------------
# Assembly
# ---------------------------------------------------------------------------


def build_document() -> str:
    if not LICENSE_PATH.is_file():
        raise SystemExit("Repository LICENSE file is missing")
    gpl_bytes = LICENSE_PATH.read_bytes()
    gpl_text = gpl_bytes.decode("utf-8-sig").replace("\r\n", "\n").replace("\r", "\n").rstrip()
    if "GNU GENERAL PUBLIC LICENSE" not in gpl_text or "Version 3, 29 June 2007" not in gpl_text:
        raise SystemExit("Repository LICENSE does not contain the GPLv3 text")
    LICENSE_TEXTS["gpl_3_0"] = gpl_text
    # Hash the line-ending-normalized text so CRLF checkouts (e.g. Windows CI) match.
    gpl_sha = hashlib.sha256(gpl_text.encode("utf-8")).hexdigest()

    metadata = load_cargo_metadata()
    windows_tree = load_windows_tree()

    parts = [
        build_header().rstrip(),
        "",
        build_native_sections().rstrip(),
        "",
        build_winfsp_external_section().rstrip(),
        "",
        build_winfsp_rs_section().rstrip(),
        "",
        build_prerequisites_section().rstrip(),
        "",
        build_frontend_section().rstrip(),
        "",
        build_tauri_nsis_section().rstrip(),
        "",
        build_rust_section(metadata, windows_tree).rstrip(),
        "",
    ]
    document = "\n".join(parts)
    # Normalize every line ending and guarantee a single trailing newline.
    document = document.replace("\r\n", "\n").replace("\r", "\n")
    while "\n\n\n" in document:
        document = document.replace("\n\n\n", "\n\n")
    return document.rstrip("\n") + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Regenerate docs/THIRD-PARTY-NOTICES.md")
    parser.add_argument("--check", action="store_true", help="verify the file is up to date without writing")
    parser.add_argument("--stdout", action="store_true", help="print the generated document to stdout")
    args = parser.parse_args(argv)

    document = build_document()
    data = document.encode("utf-8")

    if args.stdout:
        sys.stdout.buffer.write(data)
        return 0

    if args.check:
        if not NOTICES_PATH.is_file():
            print("docs/THIRD-PARTY-NOTICES.md is missing", file=sys.stderr)
            return 1
        current = NOTICES_PATH.read_bytes()
        # Compare line-ending-insensitively: Windows CI checkouts may use CRLF.
        current = current.replace(b"\r\n", b"\n").replace(b"\r", b"\n")
        if current != data:
            print(
                "docs/THIRD-PARTY-NOTICES.md is out of date; run: python scripts/generate-third-party-notices.py",
                file=sys.stderr,
            )
            return 1
        print("docs/THIRD-PARTY-NOTICES.md is up to date")
        return 0

    NOTICES_PATH.parent.mkdir(parents=True, exist_ok=True)
    with open(NOTICES_PATH, "wb") as handle:
        handle.write(data)
    print(
        f"wrote {NOTICES_PATH.relative_to(ROOT).as_posix()} ({len(data)} bytes, {data.count(b'\n')} lines)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
