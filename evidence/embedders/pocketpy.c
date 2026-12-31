#include "pocketpy.h"
#include <stdio.h>
#include <stdlib.h>
int main(int c,char**v){FILE*f=fopen(v[1],"rb");static char b[1<<20];fread(b,1,sizeof b-1,f);py_initialize();if(!py_exec(b,v[1],EXEC_MODE,NULL)){py_printexc();return 1;}py_finalize();return 0;}
